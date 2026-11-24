# X5 lane S progress

Worktree `.worktrees/x5-s`, branch `x5-s-system` (created 2026-11-24 from `dev` 221d1ce).

## S1 (2026-11-24, Opus): Win+E, Win+Shift+E, Ctrl+C — items 7 *R*, 8, 21 *R*

Start-of-session `unsafe` review: first X5 session; no asks from P, L or K yet.

Done:
- **Item 7 (Win+E opens Start too).** Cause and fix in the spec's "Changes during build". `platform/resident.rs`: after a hook chord fires, the hook swallows the real Windows key-up and injects mask key (`0xE8`) down, up, then the Windows key-up (`KEYEVENTF_EXTENDEDKEY`) in one `SendInput`. The mask at E's key-down is gone. If `SendInput` is refused, a plain Win key-up is injected so the key is never left down. `unsafe` reviewed in-session: two `SendInput` calls on stack arrays of valid `INPUT`s; accepted.
- **Item 8 (default global shortcut).** `global_shortcut::DEFAULT_CHORD = "cmd-shift-e"` (Win+Shift+E, in `chord_of`'s Windows spelling) fills a missing or invalid `system.global_shortcut` (`chord_or_default`). Lifecycle arms it always; it goes through the hook (it has Win), so it gets the Start mask too. The shortcut now opens a **new window** (was: bring forward). Settings row: shows "Shift+Win+E", "Clear" became "Reset" (only when rebound), the help text says "Opens a new Disk Atlas window…", a refused `RegisterHotKey` chord falls back to the default with "In use by another app. Back to the default; try another." Screenshot: `shots/x5/s1-shortcut-dark.png`.
- **Item 21 (Ctrl+C on a dev run).** `platform/console.rs::stop_on_ctrl_c_in_dev_runs` (debug builds only): joins the parent console when there is one and installs a control handler that flushes settings and exits 130 on Ctrl+C, Ctrl+Break or the terminal closing. Called first thing in `main`. Release builds and launches without a console are untouched.
- Checks: `cargo check -p disk-atlas`, `cargo clippy -p disk-atlas -- -D warnings` clean; `cargo test -p disk-atlas --bin disk-atlas -- global_shortcut resident console` 14 passed (one new test for the default chord).

Left:
- **macOS and Linux (X11) registration of the default chord through `global-hotkey`** (Y5) is not built: neither target can be compiled or run from this Windows machine. Needs a session with a Mac/Linux box or CI (K4's CI compile-check could carry it). Off Windows the Settings row still shows "bind this command". Wayland note ("global shortcuts are not available") belongs with it.
- Ctrl+C not exercised here (needs a real terminal Ctrl+C); hand-check below.

Hand-check for Julian (real keyboard; injected keys are skipped by the hook):
1. `cargo run -p disk-atlas` from a terminal, with Settings › General "Win+E opens Disk Atlas" on. Press Win+E several times, quickly and slowly, releasing Win before E and after E: a new Disk Atlas window each time, **Start never opens**. A lone Win tap afterwards still opens Start.
2. Win+Shift+E with no shortcut set: a new window, no Start. Settings › General shows "Shift+Win+E" under Global shortcut; Change… to Ctrl+Alt+D works and shows Reset; Reset returns to Shift+Win+E.
3. In the terminal of step 1, press Ctrl+C: the app (windows and background part) ends and the prompt returns. Check Task Manager shows no `disk-atlas.exe`.

Asks for other lanes: none.

Surprises: `keybinds::display` cannot show `platform-…` chords (GPUI's `Keystroke::parse` rejects it); the default had to be written `cmd-shift-e`, as `chord_of` writes Win on Windows.

Checkpoint: rebased on `dev`, `dev` fast-forwarded to the S1 commit.

Next: S2 (indexing that never starts; C: without storage parts), Opus / high.

## S2 (2026-11-24, Opus): indexing that never starts; C: without parts — item 20 *R*

Start-of-session `unsafe` review: **lane L `platform/hover_guard.rs::post_outside_move` accepted.** One `PostMessageW(hwnd, WM_MOUSEMOVE, 0, lparam)` to the window's own HWND, read from GPUI's window handle on the UI thread; a destroyed window makes the call fail harmlessly. Checked against GPUI 0.2.2 `events.rs`: the posted move sets `hovered` and calls `TrackMouseEvent(TME_LEAVE)`, which posts `WM_MOUSELEAVE` at once (the cursor is outside), so `hovered` goes false again with the position at -20000 and `needs_clearing` is false: no loop. `wParam` 0 means no button, so no drag starts. Lane L may fast-forward.

Done (causes in the spec's "Changes during build"):
- Reproduced cold and warm (scratch profiles, a renamed exe copy, `DISK_ATLAS_INSTANCE=s2`, `DISK_ATLAS_TRACE_INDEX=1`). Both finish with C: and X: ready and in parts (`shots/x5/s2-warm-1.png`, `s2-cold-1.png`, `s2-cold-x.png`). Cold: C: 280 s, X: 78 s. Warm: C: 172 s (catch-up survey 150 s), X: 93 s (survey 75 s).
- `state/index_store.rs`: three lost paths fixed: a budget-dropped index is queued again when a window shows its volume; a loading listing holds builds at most `LISTING_HOLD` (2 s) with a timer that wakes the queue; `forget_window` restarts the queue. The trace's "index ready" line now gives MB held.
- Published for lane L: `IndexStore::volume_progress(source) -> Option<VolumeProgress>` (phase with entries and fraction, plus whole-volume `kinds: Option<KindTotals>` kept across budget drops, `None` for service-built indexes).
- Checks: `cargo clippy -p disk-atlas -- -D warnings` clean; `cargo test -p disk-atlas --bin disk-atlas -- index_store` 6 passed (1 new).

Left:
- **The warm catch-up survey is slow** (150 s on C: for ~1,000 changed folders, 75 s on X:), and the second drive waits behind it. That is the longest "nothing happens" Julian can see. Not a stall; a performance unit (`search::refresh` survey, `refresh_checked`). Candidate: show the saved index's parts at once (its `kinds` are known the moment it loads) and survey after; or run the two drives' surveys side by side. Needs a decision: a new unit, not S3.
- Running category sizes during a full scan need `BuildProgress` to carry `KindTotals` (engine, `crates/lib/src/search/build.rs`); not built.
- No screenshot of a stall: none reproduced on a one-window run. Resident mode with windows opened and closed mid-listing is covered by the `forget_window` fix but was not driven.

Asks for other lanes:
- **Lane L:** read `volume_progress` in the storage bar instead of `ensure_kinds` → `Index::kind_totals`: it keeps the parts when an index is dropped for the budget, and gives no parts (instead of all-zero ones) for a service-built index. `VolumePhase::Waiting` is "queued behind another drive", worth its own label ("Waiting for C:…" or similar).

Surprises: another session's cleanup killed every `disk-atlas.exe` mid-run (no crash in the event log); test runs now use a renamed copy of the exe.

Julian's items addressed: 20 (causes found and fixed; the slow warm survey left as a follow-up).

Checkpoint: see the commit below.

Next: S3 (iPhone), Sonnet / medium.

## S3 (2026-11-24, Sonnet): iPhone — item 3

Start-of-session `unsafe` review: no new asks from P, L or K in this file. No `unsafe` added.

Done (Y9):
- **Names:** the iPhone's volumes are "Internal Storage" and "Apps" (`state/sources.rs::ios_volume_name`; was "Media").
- **Photos entry:** a third volume "Photos" per ready iPhone, `platform/ios.rs::open_photos` (`Mode::Photos`: the same AFC media connection with `/DCIM` as the volume's root). It copies out with the normal copy and drag (same `IosFs`, same writer).
- **Locked/untrusted:** `Mode::Photos` checks `/DCIM` exists on open; a phone without it says `ios::PHOTOS_MISSING` ("Unlock your iPhone and tap Trust. (A phone with no photos has no photo folder yet.)") instead of opening empty. A locked or untrusted phone as a whole still shows the existing DeviceWaiting row ("Unlock …" / "Trust this computer on …").
- **Folder sizes over AFC:** new `state/device_sizes.rs::walk` (iterative, symlinks not followed, saturating, caps `MAX_ENTRIES` 200k / `MAX_TIME` 90 s / depth 64 per folder row, cancel flag; capped totals read "over …") and `Listing::spawn_device_sizes`: after a folder of an AFC source loads, its first 256 folder rows are measured one at a time in the background and each total lands on its row (`apply_totals`). Showing another folder drops the task and sets the flag.
- Checks: `cargo check` and `cargo clippy -p disk-atlas -- -D warnings` clean; `cargo test -p disk-atlas --bin disk-atlas -- device_sizes platform::ios` 17 passed (1 new: walk on a temp tree, and cancel).

Left:
- **Not seen on a real iPhone** (none here): no screenshot. Photos open path, the Trust message and the size walk's speed over AFC are untested against a device. The walk shares the device's single worker thread, so navigation interleaves with it request by request.
- Sizes are not cached between visits (walked again each time a folder loads); no running "…" state while a row is being measured (the cell is empty until its total lands).
- The WPD-only iPhone row (photos only, via Windows' own driver) is unchanged; its storage names come from the device.

Hand-check for Julian (iPhone plugged in, unlocked, trusted):
1. The iPhone shows Photos, Internal Storage, Apps. Photos opens straight into the DCIM folders (100APPLE…); copy and drag a photo out.
2. Internal Storage: folder rows get sizes after a few seconds each; moving to another folder stops the old walks.
3. Lock the phone and re-plug: the row says to unlock / tap Trust; no empty Photos.

Asks for other lanes: none.
Surprises: none.
Julian's items addressed: 3 (names, Photos, sizes, locked message), unverified on hardware.

Checkpoint: dev fast-forward pending until committed below.
