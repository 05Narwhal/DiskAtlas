# Lane W progress

Spec: `.claude/docs/design/x1-explorer-parity.md` §2, §6, §7. Plan: `.claude/docs/x-lanes.md`.

## Done

- W1 (2026-11-16):
  - `platform/shell.rs` stubs with the §6.6 signatures, plus `DragOutcome { Copied, Moved, Linked, Cancelled }` (the spec names the type without defining it). On `dev` (f5b0a2a).
  - `logging.rs`: stderr as before, plus `<cache>/logs/disk-atlas.log` (2 MB, three files, file:line on every line so GPUI's `log_err` call sites show) and a 5,000-line ring (`logging::ring()`, `pushed()` counter for follow-tail, `log_dir()`). Panic hook logs message, location and backtrace before the default hook. 3 tests.
  - §2.2 fixed: cause and fix in the spec's "Changes during build". `platform/hide.rs` (one `unsafe` `ShowWindow`, reviewed), `aux_window::{close_from_system, remove}`, main window routed in `app.rs`. Verified: before, Alt+F4 logged `window not found` + `0x80040102` + `0x80070578` and Esc logged `window not found`; after, Quick Look and Properties 20 closes each (Esc and Alt+F4) logged nothing, and Julian's hand check (Quick Look, Properties, Settings, drags, main close) logged no warning or error. `cargo test -p disk-atlas` 754 passed; clippy clean.
  - `tools/screenshot/shot.ps1`: `comma` key name.

- W2 (part, 2026-11-17):
  - §2.3 drag: cause found and fixed (spec "Changes during build"). `aux_window::caption_drag` shared by the main bar and every aux bar. Verified on the running main window: a real drag on empty bar moved it by the drag distance; double click maximizes and restores. Aux bars use the same helper; not driven (no input scripts, see Surprises).
  - §2.4 controls (sonnet-builder, reviewed): gear, pin (`window.main.on_top`), full screen (F11, `workspace::ToggleFullscreen`), divider, Min/Max/Close at 46x32, `caption_close_hover` token, icons gear/pin/pin_filled/expand/contract. Settings aux window minimizable; Quick Look pin (Windows). Dark screenshot checked.

- W2 (rest, 2026-11-17) ◆:
  - Log console (sonnet-builder, reviewed): `views/log_console.rs`, aux window "Log" (`window.log_console`), uniform list from `logging::ring()` polled every 250 ms copying only new lines, level chips, find, Follow, Copy, Open log folder; all chip/toggle changes cross-fade (`motion::QUICK`, reduced form). Ctrl+Shift+L (`OpenLogConsole`), Settings › Advanced "Open the log". `DISK_ATLAS_OPEN_LOG=1` opens it in debug builds. 3 filter tests.
  - Review fixes: incremental ring copy (was cloning 5,000 lines under the logging lock); `window.log_console` registered as a hidden setting (bounds were not saved); `keep_on_top::set` no-op under `cfg(test)` (GPUI test windows panic on native handles; 11 Quick Look tests failed).
  - Checkpoint: fmt, clippy `-D warnings` clean, workspace tests 758 + 1124 passed; log console screenshotted day and night (scratch APPDATA with `theme = day|night`). W1 and W2 fast-forwarded to `dev`.

- W3 (2026-11-17):
  - §2.5 item 2: not a merge. Both Lexar NM790 4TB disks were listed but identical. Twins now show their drive letters or device number (sidebar detail "C: · 3.7 TB"; headers "Model · C:"). sonnet-builder built it, lead moved the note to the detail column after a screenshot showed it clipped. Screenshotted day and night. 2 tests.
  - §6.6: `quick_access`, `known_folder`, `icon`, `thumbnail` real on Windows (opus-engineer; lead reviewed all 21 `unsafe` blocks: every handle/PWSTR/DC freed once, checked sizes, COM init balanced). Live on this machine: 7 pinned folders with icons, both known-folder forms, icons at size, 640x320 PNG -> 128x64. `windows` 0.61 added (already in the lock through GPUI). 5 tests + ignored `shell_live_report`.
  - `shot.ps1`: `-ProcId` (target by process, never by title) and `-Print` (PrintWindow only, so other processes' windows on top do not show).
  - `dev` NOT yet fast-forwarded: the main checkout (on `dev`) held another session's uncommitted Q4 work (`Cargo.toml`, `crates/app/Cargo.toml`, `state/thumb_cache.rs`, resvg). Branch is rebased on `dev` (6641735) and ready; the edits touch different lines.

- W4 (2026-11-17, built, not live-tested):
  - `crates/lib/src/ipc/` (frame, codec, messages; 3 tests; fuzz target `ipc_frames`, not run: needs Linux nightly). `crates/helper` = `disk-atlas-helper` (opus-engineer): session (OpenDevice only for paths in this session's last ListDevices, handle and read bounds), guards, service pipe `\.\pipe\DiskAtlasHelper`, `--service --user <SID>`, `--install --user <SID>` / `--uninstall`, per-launch `--device-helper --pipe --parent`, stdio form off Windows. `windows-service` 0.8.1 added (MIT/Apache, 2026-05-08). 11 helper tests pass; clippy on both crates clean.
  - Lead review of X5 guards: pipe DACL (fixed: user ACE was GRGW, which includes FILE_CREATE_PIPE_INSTANCE; now 0x12019b), PIPE_REJECT_REMOTE_CLIENTS and FIRST_PIPE_INSTANCE, client image check before any byte is sent, folder rule (`guards::check_acl`, fails closed), OpenDevice listed-path guard, idle exit: reviewed and accepted. Install SDDL and privilege drop read; the `unsafe` blocks in guards.rs/install.rs/pipe.rs were NOT each reviewed line by line yet.

- W4 leftovers (2026-11-17, second session): lead reviewed all 30 `unsafe` sites in `crates/helper/src/{guards,install,pipe}.rs` line by line: accepted (every LocalAlloc/handle freed once, buffers sized, ACE reads behind the size check on an OS-returned ACL, null DACL and object ACEs fail closed, `windows-service` quotes the service path and args, double-NUL privilege list, `CancelIoEx` only under the `closed` lock). One fix: the elevated per-launch helper now opens the app's pipe with `SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION` (it checked the server only after the open, so a squatter could have impersonated it). Accepted limit: the client image check trusts the user's own processes (a same-user process can inject into the real app); the threat model is "only this user, read-only", so that is in scope by design. Checkpoint: fmt, workspace clippy `-D warnings` clean, workspace tests 796 + 11 + 1127 passed. Rebased on `dev` (82f111b) and fast-forwarded W3 + W4 into `dev`.

- W5 (2026-11-17, three sessions) ◆:
  - Pieces: `lib::ipc::client` (`HelperSession`, `RemoteDevice: BlockSource`); `platform::device_helper` (service connect opens with access 0x12019b and identification QoS, then checks the server's image is the helper beside the app; Allow once over an overlapped pipe; install/uninstall behind UAC; exit codes mapped); `packaging/linux/org.diskatlas.helper.policy`. App side: `state/device_access.rs` global, `components/permission.rs` (Allow once / Always allow, shared by sidebar and explorer), Settings › Disks "Permission to read disks" row, `scan_device` through the helper on `AccessDenied`, `restart_elevated` retired. Lead reviewed every `unsafe` (two fixes, see git log `fcfc159`).
  - Session 3: Settings permission button cross-fades to "Waiting…" (`motion::QUICK`, reduced form); sidebar Allow buttons are tab stops; the permission row lines up with the table rows (empty dot slot). Screenshotted day and night: sidebar notice with both buttons, Settings › Disks. Refusal tests: squatted service pipe -> `NotHelper` (`win::connect_at(name, exe)` split out of `connect_service`; the test also proves the 0x12019b open works against a real pipe), dismissed prompt (1223) -> `Declined`, helper `folder_is_admin_only` refuses a temp folder, the build folder and an unresolvable path. Checkpoint: fmt, workspace clippy `-D warnings`, workspace tests 858 + 12 + 1149 passed. Rebased on `dev` (7cc0a65, E8). `dev` NOT fast-forwarded: the main checkout holds uncommitted Q6 work (`state/mod.rs`, `state/search.rs`, `search_field.rs`, `picture_meta.rs`, `lib search/query.rs`, new `state/search_tags.rs`) and W5 also changes `state/mod.rs`, so git refused. The branch is ready; next W session (or whoever finds the main checkout clean) runs the fast-forward first.

## Left

- Live checks need Julian at the keyboard (UAC), W4 + W5 together: (1) from `target/debug`, `disk-atlas-helper.exe --install --user <your SID>` must exit 3 without a UAC prompt (the session's auto mode would not run a service-install command, even one that refuses); (2) copy `disk-atlas.exe` + `disk-atlas-helper.exe` into a Program Files folder, run the app, press Allow once, then decline UAC: the line under the buttons says it was declined; press again and accept: the disks open; (3) Always allow: one UAC, the disks open, and after a restart they open with no prompt (service started by the user, LocalSystem with only SeChangeNotifyPrivilege opens `\.\PhysicalDriveN`, second pipe instance works under the DACL); (4) Settings › Disks › Remove permission; (5) the explorer's unavailable state with the two buttons (click a disk; never screenshotted, it needs a click and this lane does not script input).
- W6 next.
- Windows pipes to the helper must be overlapped (`device_helper::win::Pipe`): on a synchronous pipe handle a blocked read in the reader thread blocks every write from another thread (clones share the file object). `connect_service` and `launch_once` both use it.
- Julian to hand-check: dragging Quick Look, Properties, Settings bars; pin and full-screen buttons; the main bar in light (only the log console was screenshotted in both themes this session).
- Caveats from §2.4: Linux close button bypasses the "copy still running" prompt (`close_from_system`); caption buttons are 32 px top-aligned in the 48 px bar, a few px above the view buttons. Julian to judge.
- Log console polish if Julian wants it: red/amber level colours need new theme tokens; chips are mouse-only (not tab stops); long lines clip.

- Item 31 (drag crash) did not reproduce after the close fix; no cause was proven. If it recurs, the log file now holds the panic or the last lines before it; look for `device lost`/`GPU_DEVICE_LOST` (hypothesis 4).

## Asks for other lanes

- Q (or whoever works in the main checkout): commit before leaving it; uncommitted files on `dev` block every lane's fast-forward. `shell::thumbnail` is thumbnail-only; use `shell::icon(path, edge)` for the icon fallback.

- E, Q: any new window must use `aux_window` (its frame installs `close_from_system`) or call `window.on_window_should_close(cx, aux_window::close_from_system)`; closing a window in code goes through `aux_window::close_window`, never `window.remove_window()` directly.

## Surprises

- 2026-11-17: lane Q's running app keeps a Quick Look webview window on top of the screen; `shot.ps1 -Print` captures past it. Screenshots for a clean state: scratch `APPDATA` with `DiskAtlas/settings` holding `theme = night|day`.

- 2026-11-17: `tools/screenshot/shot.ps1` fails under pwsh 7 (`System.Threading.Thread` missing in Add-Type); run it with `powershell.exe -File`. Theme for screenshots: set `APPDATA` to a scratch folder holding `DiskAtlas/settings` with `theme = day|night`; capture-only, no input.

- 2026-11-17: Defender showed "Review files that Microsoft Defender will send" prompts while three lanes build. No detections; sample-submission prompts on fresh unsigned binaries and on runtime-compiled input scripts (`Add-Type` + `mouse_event`) in Temp. Do not drive the app with such scripts; screen capture only. Julian was given the admin `Add-MpPreference -ExclusionPath` command for the repo.

- `shot.ps1 -Title "Disk Atlas"` matches Claude Code's own window when the session name contains "Disk Atlas" and sends keys to it. Do not drive the app by title; Julian does hand checks and the session reads the log.
- GPUI logs through `log`, not `tracing`; the subscriber's `tracing-log` bridge carries it. Its `log_err` lines have an empty target.
- Cache-folder logic now exists three times (`state/search.rs`, `views/settings.rs`, `logging.rs`), each owned by a different lane; worth one shared helper after the lanes merge.
