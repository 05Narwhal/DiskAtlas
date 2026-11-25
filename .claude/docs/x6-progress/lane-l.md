# Lane L progress (X6)

## L3 (2026-11-25): done; `dev` fast-forward pending (stacked on L1's unreviewed commit). Lane L has no more units

Item 12 (sidebar rows that open to "does not exist", *R*). Commit 4a7cf56. No `unsafe`.

Done:
- Cause in the spec's "Changes during build": Recycle Bin rows kept the NTFS reader's ids after the volume was swapped to Windows' filesystem. Windows Recycle Bin rows are now gone everywhere; Mac trash and Desktop rows are looked up again on the Windows filesystem.
- The unnamed C: volume ("NTFS volume") is not listed under its disk; C: stays under "This computer". Its disk row has no chevron.
- Regression test `trash_rows_of_a_windows_volume_open_and_leave_out_the_recycle_bin` (failed before the fix). `state::sources` tests and `clippy -p disk-atlas --all-targets`: pass.
- Seen dark on the running build with the disks read through the helper (Julian accepted the UAC prompt): `shots/x6/l3-after.png` (this worktree, untracked). "Before" is `julian-sidebar-ghosts.png`. "Server & Data" opened (8 items).

Not seen: the disk view of C: and opening its partition from there; the label there and in the tab is still "NTFS volume".

Noticed, not fixed (not in X6): at the default sidebar width a twin disk's heading truncates before "· C:" / "· X:", so the two Lexar rows read the same. C: now has no row under it to tell them apart by.

For Julian: if you would rather keep a row under C: (named e.g. "Local Disk (C:)"), it is one condition in `read_through` (`state/sources.rs`).

Left for `dev`: lane S's review of L1's `unsafe` (below), then rebase `x6-l-chrome` on `dev` and `merge --ff-only` (brings L1's guard, L2, L3).

## L2 (2026-11-25): done; `dev` fast-forward pending (stacked on L1's unreviewed commit)

Items 7 (thumbnail loading feedback) and 11 (indexing glow). `x6-l-chrome` is rebased on `dev` (with P2), so one `merge --ff-only` brings L1's guard and L2 together once lane S accepts the L1 `unsafe` below. L2 adds no `unsafe`.

Done:
- Spinner in the icon corner after 150 ms (`components/thumb_spinner.rs`, `state/thumbnails.rs` `Wait`), crossfading out; status bar "Generating thumbnails… 12 of 40". Reduced motion: still ring (not screenshotted).
- The bar holds still; a 15 % accent highlight crosses the uncounted part in 900 ms every 2.5 s, fading out over `STANDARD` when indexing ends.
- Seen on the running build, dark: list (`shots/x6/l2-list.png`) and icon view (`l2-icons.png`), scratch `APPDATA`/`LOCALAPPDATA`, so the real settings were not touched. Not seen: the fade at the end of indexing.
- Focused tests and `clippy -p disk-atlas` after the rebase: pass.

Surprises:
- A child added to an icon box before the icon is painted under it: the list spinner had to be the last child.
- Noticed, not fixed (not in X6): the "View" setting (list or icons) has no reader; `ViewState::new` always starts as a list. A settings file with `view = icons` opened as a list.
- Ctrl+2 sent by `shot.ps1 key` did not switch the view, before or after a click in the list; the View menu did. Cause not looked into: worth one real-keyboard press.

Next: L3.

## L1 (2026-11-25): done; item 2's guard half waits for lane S before `dev`

Items: 2 (stuck hover, *R*), 6 (iPhone without "Photos").

**Ask lane S (`unsafe`):** `crates/app/src/platform/hover_guard.rs`, module `win32`: `GetCursorPos` + `WindowFromPoint` (`pointer_over`, new) and `PostMessageW` (`post_outside_move`, accepted in X5, now takes the `isize` handle read when the watch started, so it can outlive the window; the call then fails and is ignored, but Windows can reuse a handle value). It is the commit "X6 L1: hover guard asks the system where the pointer is" on branch `x6-l-chrome`, **dev fast-forward pending** that review. Record "accepted" or the fixes here or in `lane-s.md`. After it: rebase `x6-l-chrome` on `dev` and `merge --ff-only`.

Done:
- Item 2, two causes (spec "Changes during build"): hover-keyed animation wrappers reset element state (`titlebar::window_control`, Properties rating stars), and the X5 guard cleared hover under a pointer resting on the title bar. Z2's hypothesis (unhandled `WM_NCMOUSELEAVE`) was wrong: GPUI handles it.
- Regression test: `titlebar::window_control_hover` (failed before the fix).
- Seen with a real cursor (`SendInput`) on the running build: min, max, close and gear, left in one move or slowly, up off the window, right, left, down into content; minimize and maximize clicked. All at rest afterwards; resting on a button stays lit (`shots/x6/l1-hover.png`, in this worktree, untracked). Stars: lit 1 to 3 at rest, cleared by a one-move exit (`l1-stars.png`).
- Item 6: "Photos" entry, `ios::open_photos`, `Mode::Photos` removed. Julian's phone shows "Internal Storage" and "Apps" (`l1-iphone.png`).

Consequence to know: the "Unlock your iPhone and tap Trust" text of the Photos entry (a paired phone that shows no `/DCIM`) went with it. The not-yet-trusted and locked states from the device list keep their own hint.

For Julian (real mouse, with Seelen running): flick off the top of the window from minimize, maximize, close and the gear; click minimize, restore from the taskbar. Nothing should stay lit.

Surprises:
- `with_animation` puts its key into the element ids below it. Never wrap an element that has `on_hover` (or any state) in an animation keyed by something that state changes.
- Driving the app resizes and saves window geometry into the real settings file (`window.properties`, `start.last`, folder history); restored by hand this session.

Left: Linux keeps the old hover behaviour on leaving the window (as X5).

Next: L2.
