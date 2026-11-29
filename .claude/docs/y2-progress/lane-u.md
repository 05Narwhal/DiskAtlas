# Lane U progress

## U1 (done, 2026-11-28)
Items 8, 9, 10, 11, 15 row, 29 (light cards, Start with Windows). Files: views/settings.rs, state/settings.rs, lifecycle.rs, platform/integration.rs, platform/single_instance.rs.
- Dot centred on the label's first line; preview centred; segments become a dropdown when room (window - 280) < 420 px or labels don't fit (`segments_fit`, tested); min width stays 640.
- Themes group and its dead code removed; Experimental row added (`experimental.enabled`, off).
- Light cards get a hairline border (light only). Tagged debug instances skip the real Run key (set_resident_run, migrate).
- Checks: clippy -D warnings clean, `cargo test -p disk-atlas settings` 44 passed. Dark screenshots at ~760 px: General and Keyboard (presets row is a dropdown there). Not shot: light theme, exactly 640 px (Z does light).
- Built with CARGO_BUILD_JOBS=2 after a memory-pressure kill at 4.
- Advisor: 1 call (before commit); followed.
- For H1: switch the Experimental help to `writable_formats()` when it exists.

## U2 (done, 2026-11-29)
Item 12 (R) and the hover tween helper. Files: views/settings/accent.rs, theme/mod.rs, components/hover_tween.rs (new), components/mod.rs, views/settings.rs (section list), design file "Changes during build".
- Pill: fixed 160 px preview column, note always laid out (opacity). Screenshot at 5-colour spot check (custom pink with note, teal preset without): pill 481–641 in both.
- Blur: `fade_in` faded toward the unveiled palette (glass alpha climbed to opaque, then snapped back); now fades toward `shown_colors`. Background re-apply only on a material change (guess). Live blur drop not traced; Julian to confirm.
- `hover_tween(element, name, index, rest, over, window, cx)`: used by the Settings section list. Lane T can use it once on dev.
- Checks: clippy -D warnings clean, `cargo test -p disk-atlas hover_tween` 1 passed. Dark only; light in Z.
- Advisor: 1 call (before commit): found the fade_in cause and the animation-id collision; both fixed.

## U3 (part 1, Windows done, 2026-11-29; Linux and macOS NOT done)
Item 14. Files: platform/integration.rs, views/settings.rs, packaging/linux/diskatlas.desktop, design file "Changes during build".
- Trace: see the design file's U3 line. Fix = default verb `open` on HKCU `Directory\shell` and `Drive\shell` + `extend_record` for old records. Row renamed, help per OS, `words` field for search.
- Verified: fresh-pwsh `Invoke-Item <folder>` and `Invoke-Item C:\` hit a marker command with the verbs set (and not without). `#[ignore] live_folder_handler_round_trip` (scratch APPDATA, real HKCU): on/off, and on from a V3-style 3-value record, registry exports byte-identical to the backup in `X:\disk-atlas-testing\profiles\u\backup`. Julian's own handler (his HKCU points at the main checkout's debug exe) is untouched. NOT run end to end: `ii .` launching the real Disk Atlas window.
- Checks: clippy -D warnings clean (Windows), `cargo test -p disk-atlas integration` 10 passed, settings test for the row's search words passed.
- Also: `MimeType=inode/directory;` added to the desktop entry (package-linux.sh installs it as disk-atlas.desktop).
- **Left: U3 is relaunched as part 2** (the manager validates unit ids, so there is no `U3b`; when you read this as the next U3 session, part 1 is done, do only the list below):
  0. First, Linux clippy and `cargo test -p disk-atlas integration` in WSL: this diff touched `cfg(not(windows))` branches (`FOLDERS_HELP`, `extend_record`'s allow) that nothing has compiled yet.
  1. Linux `disable` fails when the previous default was empty (WSL: `xdg-mime query default inode/directory` is empty), leaving us as the default. Do as the portal does: record `~/.config/mimeapps.list` bytes (or "absent"), on off restore if untouched since else remove only our `inode/directory=` line; pure set/unset functions with tests.
  2. Linux D-Bus `org.freedesktop.FileManager1` (`ShowFolders`, `ShowItems`, `ShowItemProperties`) in a `--file-manager` zbus mode mirroring `portal.rs`; a user D-Bus activation file under `~/.local/share/dbus-1/services/` written on enable and removed on off (record any file already there); URIs untrusted and capped; forward to the running window like `--select`. Help text then may name "Show in folder".
  3. WSL test: no GUI needed. An `#[ignore]` test with scratch XDG dirs, a user desktop file whose Exec is a marker script, `xdg-open .` and `gio open .`, default restored after off. cargo is on PATH only in `bash -lc`; reuse a `~/da-x7*` target dir. `dbus-send` against FileManager1 on the session bus (dbus-daemon exists).
  4. macOS (unsafe FFI, can't compile here): `LSSetDefaultRoleHandlerForContentType` / `NSWorkspace setDefaultApplication`, Info.plist `public.folder` `Alternate`, restore Finder; answer from Apple's docs whether `open .` honours it and say so in the row's help. Mark "not compiled, not driven"; hand-check line. Needs `Toggle::available` and the Info.plist.
- Also checked before the commit (advisor's list): with the verbs set, `explorer.exe <folder>`, `explorer.exe shell:Downloads`, `explorer.exe C:\` and `/select,` never reach our command (marker empty), so Explorer's own entry points and the shell-place bounce cannot loop; the app has no in-app call that opens a folder through the default verb. Registry exports identical to the backup after every probe.
- Not shot: the renamed row (and its ~120-char Windows help under `line_clamp(2)`) at 640 px; go to General, System integration. Hand-check line for Julian: row text at 640 px; `ii .` after turning the row on in a real run (not driven here).
- Advisor: 2 calls (after the trace: fix choice, restore the registry I had left altered, extend old records, Linux scope; before commit: probe Explorer's own entry points and in-app folder opens, both clean; screenshot gap noted; hand-off id).

## U3 (part 2, 2026-11-29): Linux and macOS
Files: platform/integration.rs, file_manager.rs (new), main.rs (one `--file-manager` branch), views/settings.rs, packaging/linux/diskatlas.desktop (part 1), tools/package-macos.sh, design file.
- Linux off-switch fixed (record + restore `mimeapps.list`, pure `mimeapps_unset`/`mimeapps_folder_default`/`mimeapps_path`, tested); `is_enabled` reads that file first (xdg-mime 1.2.1 headless ignores it). FileManager1 service and its user activation file (record field `service`, round-trip tested).
- Verified in WSL (kali, copy under `~/da-y2u`, paths rewritten): `#[ignore] live_linux_folder_handler_round_trip` passes: two starting lists with another file manager as default, on: `gio open <folder>` runs the handler, the service file exists; off: `mimeapps.list` byte-identical, service file gone, `gio open` no longer reaches the handler, record gone. Real `~/.config` untouched. A built `disk-atlas --file-manager` on a private session bus (`dbus-run-session`) answers `ShowFolders`, `ShowItems`, `ShowItemProperties` (introspected; replies returned).
- NOT verified: that a D-Bus call launches the right `disk-atlas [--select] <path>` (no `strace` in WSL; only the URI parsing is unit-tested). `xdg-open .` end to end: WSL's xdg-open sends folders to Windows (desktop "wsl") and the app cannot start under WSLg (GPUI Wayland `UnsupportedVersion`), so "not driven".
- **Pre-existing, not mine:** the Linux build of `dev` fails in `preview/image.rs:88` (`image::ImageFormat: From<gpui::ImageFormat>` not satisfied on Linux; X9 A4's photo orientation); I patched only the WSL copy. Nightly clippy 1.102 in WSL also flags `bool::then` in `preview/exif.rs`, a GOLDEN_RATIO constant and a `to_string` in `state/menus.rs` tests. None in U3's files. Someone should fix `image.rs` for Linux (lane Z or a quick-fix).
- macOS: written blind (Command-based `defaults`, no FFI, no unsafe); see the design file's guess line. Hand-check on a Mac: the row appears on General, turning it on sets `defaults read -g NSFileViewer`, off restores; whether `open .` changes.
- Advisor (part 2): 1 call, before the commit: stage the new file, qualify the two help lines (done), try to observe the launch (a `ps` poll saw no child again: still not verified), lane-end screenshot gap, mention the Linux build break.
- **For Z (screenshots never taken for lane U's "done when"):** Settings at 640 px and at full width, dark and light: General, System integration (the renamed row and its help must not clip; the Windows help is about 120 characters under `line_clamp(2)`), the accent pill across colours, the Experimental row.
- Windows checks again: clippy `-D warnings` clean, `cargo test -p disk-atlas integration`, `file_manager`, `the_folder_handler` pass. No registry run this session (registry code untouched); WSL scratch folders removed.
