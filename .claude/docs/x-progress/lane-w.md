# Lane W progress

Spec: `.claude/docs/design/x1-explorer-parity.md` §2, §6, §7. Plan: `.claude/docs/x-lanes.md`.

## Done

- W1 (2026-11-16):
  - `platform/shell.rs` stubs with the §6.6 signatures, plus `DragOutcome { Copied, Moved, Linked, Cancelled }` (the spec names the type without defining it). On `dev` (f5b0a2a).
  - `logging.rs`: stderr as before, plus `<cache>/logs/disk-atlas.log` (2 MB, three files, file:line on every line so GPUI's `log_err` call sites show) and a 5,000-line ring (`logging::ring()`, `pushed()` counter for follow-tail, `log_dir()`). Panic hook logs message, location and backtrace before the default hook. 3 tests.
  - §2.2 fixed: cause and fix in the spec's "Changes during build". `platform/hide.rs` (one `unsafe` `ShowWindow`, reviewed), `aux_window::{close_from_system, remove}`, main window routed in `app.rs`. Verified: before, Alt+F4 logged `window not found` + `0x80040102` + `0x80070578` and Esc logged `window not found`; after, Quick Look and Properties 20 closes each (Esc and Alt+F4) logged nothing, and Julian's hand check (Quick Look, Properties, Settings, drags, main close) logged no warning or error. `cargo test -p disk-atlas` 754 passed; clippy clean.
  - `tools/screenshot/shot.ps1`: `comma` key name.

## Left

- W1 is committed on `lane-w-window`, not on `dev` yet (only the stubs are). It goes to `dev` with W2's checkpoint.
- Item 31 (drag crash) did not reproduce after the close fix; no cause was proven. If it recurs, the log file now holds the panic or the last lines before it; look for `device lost`/`GPU_DEVICE_LOST` (hypothesis 4).

## Asks for other lanes

- E, Q: any new window must use `aux_window` (its frame installs `close_from_system`) or call `window.on_window_should_close(cx, aux_window::close_from_system)`; closing a window in code goes through `aux_window::close_window`, never `window.remove_window()` directly.

## Surprises

- `shot.ps1 -Title "Disk Atlas"` matches Claude Code's own window when the session name contains "Disk Atlas" and sends keys to it. Do not drive the app by title; Julian does hand checks and the session reads the log.
- GPUI logs through `log`, not `tracing`; the subscriber's `tracing-log` bridge carries it. Its `log_err` lines have an empty target.
- Cache-folder logic now exists three times (`state/search.rs`, `views/settings.rs`, `logging.rs`), each owned by a different lane; worth one shared helper after the lanes merge.
