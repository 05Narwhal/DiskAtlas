# X lanes: Julian's end-of-lanes hand check (2026-11-18)

Collected from `lane-w.md`, `lane-e.md`, `lane-q.md`. `dev` at 1467ae9 holds all three lanes. Gates on `dev` today: fmt clean, clippy `-D warnings` clean, `cargo test --workspace` 2077 passed (44 ignored). Screenshots (capture only, by pid, day and night): `shots/main-*.png`, `shots/log-*.png`.

## Seen in today's screenshots (both themes read correctly)
- [ ] Main bar: the "New" button looks clipped/overlapped by a second element ("New" over a stray chevron) in the command bar, both themes. Check at full width.
- [ ] Two "Pictures" rows under Pinned (known from lane E).
- [ ] Sidebar permission box on Windows shows "Start Disk Atlas with sudo or pkexec…" and no buttons in a plain debug run (`any_button` false, probably no `disk-atlas-helper.exe` beside the app). Confirm the Allow buttons appear with the helper built; the text is wrong for Windows either way.

## Lane W (need real input or UAC)
- [ ] W4+W5 helper: `disk-atlas-helper.exe --install --user <SID>` from target\debug exits 3 with no UAC; app + helper in a Program Files folder, Allow once, decline UAC (message), accept (disks open); Always allow (one UAC, no prompt after restart); Settings > Disks > Remove permission; the explorer's unavailable state with two buttons.
- [ ] W6A: Settings > General > System integration "Open folders with Disk Atlas" and "Win+E opens Disk Atlas": on, then off, Explorer back to normal.
- [ ] W6B: global shortcut without Win (Ctrl+Alt+D) and with Win, app closed and open, sign out/in; Clear removes `HKCU\...\Run\DiskAtlasAgent` and the agent exits.
- [ ] W7: right-click Share (one file, several), Open with, Set as desktop background; drag a file out to another app.
- [ ] W8: `target\debug\disk-atlas.exe --pick open --filter "Text|*.txt"` with Enter, double-click, Cancel/Esc/close (exit 1, empty stdout); `--pick save --name a.txt` over an existing file; `--pick folder`; `--pick open-multiple`; `--allow-disks` in an image; `--parent <hwnd>`.
- [ ] W9 (Linux only, NOT live): install the two packaging files, switch on, sign out/in, Open and Save in gedit and a Flatpak app; Cancel; off restores portals.conf byte for byte.
- [ ] Drag the Quick Look, Properties and Settings bars; pin and full-screen buttons; main bar in light.
- [ ] Item 31 (drag crash): did not reproduce; if it recurs read `<cache>/logs/disk-atlas.log`.

## Lane E
- [ ] E6 drag and drop: drag works from rows; drop outline; Ctrl/Shift at drop; a folder dropped on a pinned row must not also pin it; spring-loading; edge scroll.
- [ ] E8: rebind a key, see it in the right-click menu, conflict notice, Reset, light and dark.
- [ ] Ctrl+L path field and icon view (not run); light and dark of toast, bin view, menus, Settings.
- [ ] Review `platform/volume.rs` `unsafe` (volume serial) if not already done.

## Lane Q
- [ ] See `lane-q.md` (HTML popup window keeps no keyboard focus; minimap misses narrow features). Quick Look: Markdown, HTML, 3D models, EXIF, thumbnails, search tags and chips, byte viewer.

## Not driven by any lane (no input scripting by policy)
Settings, Properties, Quick Look, context menu, Recycle Bin view, picker window: no new screenshots today, only main and Log. Lane E screenshotted menu, Bin and Settings in both themes earlier.
