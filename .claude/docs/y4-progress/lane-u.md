# Y4 lane U progress (the app)

## U1: one card, one disk; the disk size that disappears (2026-12-02, 12-03)

Both causes are in `design/y4-app.md` "Changes during build", written before the fixes.

- **The SD card shown twice (§1).** Windows' WPD mass-storage shim (`swd#wpdbusenum` id, protocol `MSC:`, storage `M:\`) was listed as a camera. `platform/wpd.rs` `is_volume_backed` leaves it out by id, before opening it. Seen on Julian's card (elevated, read-only): one "Generic STORAGE DEVICE 119.1 GB" with one volume "NIKON D7100 exFAT".
- **The size that showed "…" (§2).** The flex row took its missing width out of the size (boxes of 9 and 26 px, reproduced as image 4). Facts are now `middle_text::whole_line`: whole, or faded out when even a 20 px name leaves no room. A disk heading says the twin's drive letter in the fact ("C: · 3.7 TB"). The This computer rows' disk model is a note: it still shares the row, and paints nothing where only "…" would be left. An APFS role name ("Macintosh HD System") now cuts the name with an ellipsis and keeps the role.
- At the narrowest sidebar (180 px) the removable card's size does hide: its Eject button keeps its width while invisible, and there is no room for both. Kept on purpose (design "Changes during build", 12-03).
- **Checks:** `cargo fmt --all --check`, `clippy -p disk-atlas --all-targets --all-features -D warnings`, focused tests (31 passed, the ignored probe run by hand). Screenshots in `X:\disk-atlas-testing\y4-u\shots\` (`before-240`, `after-dark-clicked`, `after-light-clicked`, `after-narrow2-clicked`).
- **For later units.** Disks need elevation to show their volumes: `X:\disk-atlas-testing\y4-u\elevated-shot.ps1` (admin runner; `-Tag`, `-Theme night|day`, `-Width`, `-Clicks 'x,y'` posted to the window) starts the build on the lane profile `X:\disk-atlas-testing\profiles\y4-u` and screenshots it. Pass its arguments as `-ScriptArgs @('-Tag','x')`. `tools/screenshot/shot.ps1` fails under `pwsh`; run it with `powershell.exe`.

**Open.**
- unverified: a real phone or camera still listed with the shim filter in place (none plugged in; their `usb#vid_` ids are covered by a test) -> hand-check
- unverified: the size's fade watched in motion while the sidebar is dragged; "Writing on" and an APFS role name at narrow widths (no such row in the test sidebar) -> Z

```
NEXT: U2 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U2)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## U2: tear-off and docking as real windows (2026-12-03)

The previous U2 session left the whole rewrite uncommitted and unreported (a crash); it compiled, so I kept it, committed it (`73e49bc`), audited it against §3 and §4 and ran it. Mechanism and its reason are in the design's "Changes during build" (U2, 12-03).

- **What it does** (seen by hand-driving the running build with a real mouse): pulling a tab out of a multi-tab strip makes a real window at once that morphs out of the tab and follows the pointer; release leaves it. A single-tab window is lifted itself. Dragging either onto another window's strip shrinks it into a placeholder tab there (the strip opens a slot, the source window closes if it had only that tab); release adopts the tab. Esc puts everything back (both tabs in the source window, no extra window).
- **Cleanup in this session:** removed the unused `Frame::contains`; `cargo fmt --all`, `clippy -p disk-atlas --all-targets --all-features -D warnings` clean; `cargo test -p disk-atlas tab` 65 passed (the new `state/tab_drag` arithmetic tests are among them).
- **Evidence:** `X:\disk-atlas-testing\y4-u\shots\u2-tear-held.png`, `u2-dock-held.png`, `u2-dock-released.png`; frame sheets in `X:\disk-atlas-testing\y4-u\u2\run3\` and `run4b\`; the driver is `X:\disk-atlas-testing\y4-u\u2\drag.ps1` (`run.ps1 tear|esc <name>`, `dock-run.ps1`).

**Open.**
- unverified: the same drags in the light theme, a maximized source window, a second monitor with a different scale, and a multi-tab window docking into another window's strip at a slot between tabs (only whole-window docking and the tear-off were driven; the strip code is shared) -> Z
- unverified: the per-move `SetWindowPos` timing (the `tab drag: SetWindowPos per pointer move` log line was not read) -> Z
- unverified: macOS and Linux keep the Y2 behaviour (release-time tear-off) and were not built -> Z

```
NEXT: U3 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U3)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```
