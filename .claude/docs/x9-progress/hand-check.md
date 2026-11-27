# X9 hand check (Julian)

Unit F, 2026-11-27, `dev`. Gates: fmt clean, workspace clippy `-D warnings` clean, `cargo test --workspace` 1930 passed, 0 failed, 49 ignored. Atlas crates: `atlas-fs-core` 41, `atlas-hfs` 146, `atlas-hfsplus` 358 passed, clippy and fmt clean. One test fix: the X8 catch-up test failed about 3 runs in 8 (NTFS gives a sub-folder's time late); 40 of 40 after.

## Before you build

Your main checkout's `Cargo.toml` points at crates.io `26.0.2-a`. **Those versions have no write support, so `dev` does not build with them.** Either publish new versions of `atlas-fs-core`, `atlas-hfs` and `atlas-hfsplus` (your ask), or put the path entries back, with `version = "26.0.2-a"` (the committed `0.1` does not resolve either):

`atlas-fs-core = { version = "26.0.2-a", path = "X:/Documents/Coding/Projects/Libraries/Rust/atlas-fs-core" }`, and the same for every `atlas-*` line.

Writing to a real disk also needs the helper service reinstalled (the old one does not know the write messages).

## Older problem, not fixed, worth fixing first

**A move to another drive of a folder that holds links (symlinks, junctions) loses the links.** They are not copied, the size check does not see them, then the source folder is removed. What the links point to is not touched. Until fixed, do not move such a folder across drives. (`ops::move_across`; found in A2.)

Also from A2: Replace can send an open image to the Recycle Bin (only the sources are checked).

## Items 1 to 22, by eye

| # | Do | Expect |
|---|---|---|
| 1 | Copy something big, then a second thing | One Transfers window; the second stacks under the first (waits if same disk). Pause, Resume, Cancel, Details, Dismiss; close it and reopen from the footer; Tab order; more than 5 rows |
| 2 | Open the picker (Lumen, or `docs/file-picker.md`) | New folder in save and folder modes; search hits can be picked; filter menu and its fade. Watch for a hang while the index updates (seen once) |
| 3 | Rename, click outside | Rename ends |
| 4 | Type a name with spaces | Spaces appear |
| 5 | Ctrl+Left/Right, Ctrl+Backspace in the name field | Word jumps (search field and Settings fields were not done) |
| 6 | Your HEIC photos, also one on the HFS+ disk | Thumbnails, Quick Look, size and Exif in Properties |
| 7 | HFS+ disk's file page | Columns use the width. Your saved `columns.disk.kind = 48` stays until you double-click that divider once |
| 8 | Click right of the last breadcrumb | Nothing; Ctrl+L still edits the path |
| 9 | Drag 2,000+ files from a zip or the HFS+ disk to Explorer | Our window keeps painting; **look whether Explorer's window greys out** while it waits. Drag the same onto a second Disk Atlas window: a 1 to 4 s wait, then every file. Also let go early: the drag can take 1 to 10 s to start (debug build) |
| 10 | Drag over a folder's name, then right of it on the same row | Name: into the folder. Elsewhere: into the open folder, list outlined |
| 11 | Ctrl+A, click one item (HFS+ too) | Only that item |
| 12 | Open a folder, go up | Nothing selected |
| 13 | Videos that looked wrong before | Right shape (tell me which if any are still wrong) |
| 14 | Phone photos held upright | Upright in Quick Look, thumbnails, Properties |
| 15 | A folder of many videos and photos on the HFS+ disk | Thumbnails arrive without opening Quick Look. The cause was inferred, not traced |
| 16 | Hold a drag over a folder; sidebar place; breadcrumb | Flash, opens, drag goes on, window goes back after. Settings → General has the delay |
| 17 | See "Write test" below | |
| 18 | Ctrl+C / X / V: two windows, to and from Explorer, from HFS+ and a zip; menu clicks; undo a paste | Files arrive; cut from a read-only volume is greyed |
| 19 | Drag from empty space, list and icons; with Ctrl, Shift; to the edges | Rectangle selects and scrolls; dragging by a name still drags the file |
| 20 | Scroll far down, go elsewhere, come back within 10 min | Same position |
| 21 | Rename | A line under the text, no box |
| 22 | Settings → Appearance → Accent | Blue (default), Teal, Indigo; switch live; check Quick Look, storage bar, installer |

Also never checked: motion and reduced motion, the toast, selection and refresh after a paste or drop, the 10,000-file copy stall target (not traced).

## Write test (item 17)

**Only on a copy of an HFS+ image first.** Copy the `.img`, open the copy, Enable writing, then: New folder, rename, paste a few files, move one, delete one, turn writing off. Check with `wsl -d kali-linux fsck.hfsplus -fn <copy>`: it should say the volume appears to be OK. Then open some pasted files and compare.

Not yet done by anyone: a write through the real helper on a physical disk, and any volume written by a real Mac (hard links, attributes). Only after the image test, and only if you want to, try your real disk, with a backup.

Known gaps: `disk-atlas.exe <image>` opens the folder, not the image; Enter on a `.img` row errors (1155); cut and paste of rows inside a writing volume; need-init journals, wrapped volumes and external journals are refused.

## Your decisions

1. With Windows Clipboard History or Mouse Without Borders running, Ctrl+C from a disk or zip stages the files at once, not at paste time. Keep, or limit by size?
2. The "Enable writing" and delete confirmations are native light prompts. Theme all prompts (small unit)?
3. Every picker launch updates the whole search index. Should the picker only read the saved one?

## Screenshots (unit F)

`shots/x9/f/`: 28 dark and light screens taken from a scratch profile (main, rename, marquee, context menu, settings, picker, Quick Look video and rotated image, transfers, HFS read-only, Enable writing prompt, Writing on, New folder rename). The Sonnet subagent hit the weekly limit before finishing, so the set is partial: no light toolbar-with-image-selected, no drop-target or spring-loaded-folder shots, no motion. Seen and fine: transfers, the Enable writing prompt, the Writing on sidebar mark and header. One small oddity: the Properties pane shows the owner of a new folder on an HFS+ image as "User 99" (the image's ignore-ownership default), which reads oddly.
