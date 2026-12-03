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

The previous U2 session left the whole rewrite uncommitted and unreported (a crash); it compiled, so I kept it (`73e49bc`), audited it against §3 and §4 and drove it. Mechanism and its reason are in the design's "Changes during build" (U2, 12-03).

- **Seen by hand-driving the running build with a real mouse** (non-elevated, lane profile, dark and light):
  - *Tear-off:* pulling a tab out of a multi-tab strip makes a real window at once, morphing out of the tab and following the pointer; release leaves it where it is. A single-tab window is lifted itself.
  - *Whole window onto another strip:* the source window follows, shrinks into a placeholder tab in the target's strip, the target adopts the tab on release and the source window closes (2 windows -> 1, both tabs in the target).
  - *Item 9, a tab of a two-tab window carried to another window* (`run6` dark, `run7` light): pulled out, it followed as a window, entered A's strip (the window shrank into the strip, the held tab followed along it), left the strip downward (the window came back under the pointer), re-entered and was released: A has "fixtures" and "Julian", B has one tab, 2 windows.
  - *Esc* mid-drag: both tabs back in the source window, no extra window.
  - `TabSnapshot` is the same one Y1's tear-off used: history, cursor row, view mode, search text.
- **Timing (debug build, rule 5):** the floating window had drawn 408-467 ms after the pull (the two-frame signal fired every time; the 500 ms timer did not); `SetWindowPos` per pointer move mean 1.4-2.3 ms, worst 8.6 ms (22-73 moves per drag).
- **Checks:** `cargo fmt --all`, `clippy -p disk-atlas --all-targets --all-features -D warnings` clean; `cargo test -p disk-atlas tab` 65 passed (the new `state/tab_drag` arithmetic tests among them). Removed the unused `Frame::contains`.
- **Evidence:** `X:\disk-atlas-testing\y4-u\shots\u2-tear-held.png`, `u2-dock-held.png`, `u2-dock-released.png`, `u2-multi-dark-sheet.png`, `u2-multi-light-sheet.png`; recordings and sheets in `X:\disk-atlas-testing\y4-u\u2\run3`, `run4b`, `run6`; driver `X:\disk-atlas-testing\y4-u\u2\multi.ps1` (takes `ui.lock`, always releases the button).
- **Slip, recorded:** my first drag runs (12:15-12:22) used real mouse input without `X:\disk-atlas-testing\ui.lock`, with lane C's windows on screen (they show in `run4b`). One aborted run left the left button held until I released it; one run's clicks landed on the wrong window of my own app. Nothing outside the lane profile and its fixtures folder was written. The driver now takes the lock and releases the button in a `finally`.

**Open.**
- unverified: the dock and strip-entry frames were looked at in 9-12 fps contact sheets (about 1 frame in 5 to 7), so "no empty frame" and "the placeholder within one frame of entry" are not counted at 60 fps -> Z
- unverified: a maximized source window, a second monitor with another scale, and the slot between two existing tabs of the target (A had one tab in the item 9 run) -> Z
- unverified: macOS and Linux keep the Y2 release-time behaviour; the non-Windows arms of `platform/tab_window.rs` are written but not built -> Z

```
NEXT: U3 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U3)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## U3: tab styles, Settings hover, palette icon, sideways scrollbar (2026-12-03, PARTIAL: usage limit)

- **Item 15 cause (§6):** `hover_tween` wrapped the whole row in `with_animation` whose key changes at each hover change, so the row's state was reset and `on_hover(false)` never came (the X6 Z2 fault). Fix: `hover_fill` in `components/hover_tween.rs` puts the fade on a layer of its own behind the content; the Settings sidebar uses it. It was the only caller.
- **Item 16 (§7):** new `assets/icons/ui_palette.svg`, `Icon::Palette`; the sidebar's Appearance row uses it (`section_glyph` returns a path). No page-header icon exists in the code, so none was changed.
- **Item 12 (§5):** both variants are in `tab_strip.rs`, picked by the env var `DISK_ATLAS_TAB_STYLE` (`a` joined with feet curves, no inactive fill and hairlines; `b` accent line). Default is A. NOT yet asked: no screenshots were looked at, no `ask.ps1 -Kind decide` sent, the env var is still there.
- **Item 11 (§8):** `components/h_scrollbar.rs` (overlay, fade, drag, page on track click; 3 tests), wired into the Explorer list view for Details. The app had no vertical scrollbar to copy. Not looked at in the running app.
- Checks: fmt, clippy `-D warnings` clean, focused tests passed. Driver `X:\disk-atlas-testing\y4-u\u3-shot.ps1` has a bug: pass `-Steps` as one array (`-Steps @('c:276,20','s:x')`).

**Open.**
- unverified: all of U3 by eye, dark and light (tabs A/B, Settings hover with fast exits, palette icon, scrollbar on a narrow window)
- decision owed: A or B via `ask.ps1 -Kind decide` with screenshots, then remove the env var
- unverified: Columns view and Recycle Bin scrollbar (Columns does not exist yet)

```
NEXT: U3 (resume: finish the checks above, ask A/B, then U4)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## U3: finished: driven by eye, tab look chosen (2026-12-03)

Resumes the partial entry above.

- **Seen in the running build** (non-elevated, lane profile, dark and light; screenshots in `X:\disk-atlas-testing\y4-u\shots\`):
  - *Tabs, the two variants asked about:* A was not joined (see the design's "Changes during build"); fixed first. Both variants: `u3-tabs-choice.png` (Transparency off), A with Transparency on: `g-night-glass.png`, `g-day-glass.png`.
  - *Settings hover:* reproduced on a build with the fix reverted (`k-sheet.png`, left), gone with it; hover still lights the row under the pointer.
  - *Palette icon:* sidebar, dark and light.
  - *Sideways scrollbar (Details):* wakes at the bottom edge, thumb drags, a click on the track pages both ways, hides afterwards; the header scrolls with the rows; real Shift+wheel and a posted sideways wheel still scroll (`sb-night.png`, `sb-day.png`, `v-sheet.png`, `sw-sheet.png`).
- **Tab choice, asked and answered** (e1203154743627, recommended A): Julian chose "accent line style but without the blue line at top at all". Built: B's flatter tabs with no line; A, the line, the switch and the env var removed (`titlebar.rs` is back to its pre-U3 form). Screenshots dark and light, with and without the blur: `shots\f-sheet.png`. In light, the active tab's fill is close to the inactive ones; the shape, the text and the close button carry the selection.
- **Checks:** `cargo fmt --all`, `clippy -p disk-atlas --all-targets --all-features -D warnings` clean; `cargo test -p disk-atlas -- tab scrollbar thumb dragging` 91 passed, 1 ignored (after the answer).
- **Driver:** `X:\disk-atlas-testing\y4-u\u3-shot.ps1` (steps at its top and in its `switch`; the real-mouse ones wait for 6 s of idle; take `ui.lock` around it).

**Open.**
- missing: the sideways scrollbar in the Columns view (the view does not exist yet) -> U5
- unverified: the selection's slide between tabs, the scrollbar's fade, and the bar waking from a wheel scroll alone, watched in motion -> Z

```
NEXT: U4 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U4)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```
