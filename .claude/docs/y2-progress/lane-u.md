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
