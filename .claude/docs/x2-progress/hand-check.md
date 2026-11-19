# X2 hand-check for Julian (2026-11-19)

Written by the closing Sonnet session on `dev` after lanes L, S and P merged.

## What this session verified
- `cargo fmt --all --check`: clean. `cargo clippy --workspace --all-targets --all-features -- -D warnings`: clean. `cargo test --workspace`: 1083 app + 1207 lib pass, 0 failed.
- The debug app launches on `dev`; the main screen (dark) shows the glass look, compact command bar, gear in the caption, Home / Recycle Bin / folder pins, resizable sidebar, preview pane (`shots/x2-final-main.png`).
- Light and dark screenshots of the changed screens were taken by the lanes at their checkpoints (`shots/l7-*`, `p7b-*`, `s8c-*`).

## What this session did NOT do
- It did not walk all 35 items by hand against the running app. Only the launch and main screen were looked at. Items needing hardware or interaction are listed below from the lanes' own notes; treat them all as unchecked.
- Not seen live: blur (the screenshot tool does not capture it), drag in the customizer, two real windows on one disk, 1M-entry search timing.

## Needs your hardware
Phones (Android MTP, PTP camera), iPhone/iPad (S7), optical discs, SD cards and USB eject, UAC / disk helper permission (the sidebar currently says the helper `disk-atlas-helper.exe` is not next to the debug app), Microsoft Office installed (P5), RAR files from the wild, a Mac disk with Finder tags (S8), CMake absent on a clean clone (S4), Windows 10 resize lag.

## Per-lane checklists (copied from the progress files)

## Lane L
### Hand-check for Julian (after all lanes merge)

- Settings › Appearance: two rows of theme cards; click Night then Day; the whole window cross-fades; Light/Dark switches when the card is for the other slot.
- Drop a copy of `assets/themes/night/theme.toml` into `%APPDATA%\DiskAtlas\themes\mine\`, set `extends = "night"`, change `mark`; it appears within a second and the colour changes as you save.
- A broken `theme.toml` shows a note in Settings, never a crash.
- With a glass theme (`[glass] enabled = true`), the Transparency switch turns the window blur on and off live. On Windows 10, check resize lag.

### Hand-check for Julian

- Drag the sidebar edge; double click resets; restart keeps the width; a second window uses it.
- Unpin Home, Restore default pins brings it back at the top. Drag Recycle Bin below Desktop.
- Light mode glyph colours of the new icons.

### Hand-check for Julian

- Drag each header divider; restart keeps widths per view kind (folder, disk, search results). Double click a divider fits it. Hover a cut name or path: tooltip. Right click > Label: dots, check on the current label. Settings > Appearance > Show contents on folder icons with the icon view at 96 px or more.

### Hand-check for Julian

- Right-click a file, More: each item. Ctrl+D copies beside the original ("name (2)"); Ctrl+Z undoes. Open in terminal opens in the folder. Hide or show toggles the hidden attribute (the item disappears when "show hidden" is off).
- Log window: long lines wrap; Wrap off clips; click a line then Ctrl+C; Tab through the chips.
- Properties on a video or song with ffmpeg beside the app: a Media section; a long value (a path list, a comment) folds with More.

### Hand-check for Julian

- Right-click the toolbar > Customize toolbar...: drag a tile onto the bar between two buttons, drag a bar button to reorder, drag a bar button onto the sheet to remove it, pick Icon and text, Restore defaults, Esc. Restart: the bar is as you left it. A narrow window: the rightmost items go into More.
- Right-click a sidebar heading > Customize sidebar...: drag a section by its grip, hide a section and a few rows with the eye, Done; View > Show hidden sidebar items shows them dim; Restore brings everything back.

### Hand-check for Julian

- Night and Day: sidebar, bars and menus should show the desktop through them; Settings > Appearance > Transparency off makes everything opaque at once.
- Settings > Keyboard and Label names: chips outlined, dividers between rows.

### Hand-check for Julian
- Right-click a file in Night and Day: the menu has a light rim and shows the desktop through it. Tooltips and toasts likewise.

### Hand-check for Julian
- Light mode: Recycle Bin columns line up; menus have a rim. Try a theme with different `[shape]` radii: rows, fields and the sheet follow it live.
## Lane P
## Hand-check for Julian
- Open a .rs, .toml, .ts, Dockerfile and a shell script without extension in Quick Look and the pane: colours sensible in light and dark.
- Quick Look title bar shows only pin, full screen, close; no native maximize/close pair anywhere.

## Hand-check for Julian (P3)
- Install ffmpeg or put `ffmpeg`/`ffprobe` beside the exe; open an .mp4, .mkv, .mp3 with cover art in Quick Look: poster, facts. With ffmpeg absent: the "Install ffmpeg" notice.
- Play a real .mp4 / .mkv (H.264) in Quick Look: sound and picture together, scrub by dragging, Left/Right, K, M, loop, volume. Click the picture to pause. A 1080p or 4K clip: smooth?
- Arrow to the next file while playing: the old one stops at once (check Task Manager for stray ffmpeg).
- A video and an audio file inside a mounted HFS+ image: Quick Look plays them; icon view shows video posters.

## Hand-check for Julian (P4)
- Open a .csv, a .tsv and a semicolon file with Windows-1252 text in Quick Look: header row stays while you scroll down and sideways; footer shows the delimiter and encoding. A huge CSV (hundreds of MB): opens quickly with the "first N rows" note.
- With `pdfium.dll` beside the exe: open a PDF in Quick Look and the pane: page 1 and a facts line. Without it: the "Install pdfium" notice.

## Hand-check for Julian (P4 part 2)
- Put `pdfium.dll` next to the exe. Open a long PDF in Quick Look: scroll, zoom buttons and Ctrl+= / Ctrl+- / Ctrl+0, Width and Page, Find (Ctrl+F, Enter, Shift+Enter, Esc). A big scanned PDF: pages appear within a moment and memory stays bounded.
- A password-protected PDF: the box, a wrong password, the right one. Esc from the box, then Up/Down change file.

## Hand-check for Julian (P5 part 1)
- Open a .docx, .xlsx (with two sheets), .pptx and .odt/.ods in Quick Look, from a normal folder and from inside a disk image: headings, bold/italic, lists, tables, pictures; sheet tabs; one card per slide; dates and percentages read right in the workbook.
- Open an old .doc/.xls/.ppt: "No preview for this format." Open a corrupt or password-protected Office file: a message, no crash.

## Hand-check for Julian (P5)
- With Office installed: Quick Look a .docx, .xlsx, .pptx on a normal disk: Word/Excel/PowerPoint's own preview appears in the body within a second or two (built-in view shows first); resize and move the Quick Look window; switch tabs and files; close. No stray WINWORD/EXCEL beyond the one Office keeps for previews.
- Inside a mounted disk image the built-in view shows (no handler). `DISK_ATLAS_NO_PREVIEW_HANDLER=1` shows it for host files.
- Properties on a PDF and on an Office file: Document section with title, author, pages, words.

## Hand-check for Julian (P6)
- Select an .stl, .obj, .ply, .glb, .3mf in the pane: a still model appears in the well; drag the pane's width: it redraws shortly after you stop.
- Icon view / list: models show a grey render instead of Windows' own thumbnail.

## Hand-check for Julian (P7 part 1)
- Search a folder with photos and a few extensions, then type `canon`, `jp`, `20`, `red` in the field: values that exist are listed first with counts ("· 1,204"); a kind or colour label nobody uses is missing; nonsense text offers nothing.
- After searching Home, `C:\` and `X:\` in one session (the index budget): Task Manager stays under about 1.5 GB; going back to the first place re-indexes it with the "Indexing…" status. (S1's CPM / Seelen check is for this.)

## Hand-check for Julian (P8)
- Type `re` in the search field: the list has a light rim, rounded like menus, and fades in. Open a video in Quick Look: the control bar is translucent with a rim; hover the scrub bar: the time tip has the rim.
- Arrow between files in Quick Look: content fades in rather than snapping.
- Night and Day both.

## Hand-check for Julian (P7 part 2a)
- Search Home (or any big folder) twice with the app closed between: the second start says "Indexing..." only briefly; results appear within a few seconds; a file you added to a folder since then is found, one you deleted is gone.


## Hand-check for Julian (P7 part 2b)
- Ctrl+F, type `holiday`: the list starts with `Name contains "holiday"`, then any real values (camera, extension, year) with counts. Type `qzx`: the name row, plus only the guesses the index cannot yet rule out; once indexing finishes, only the name row.
- Open a second window (Ctrl+N) on the same disk and search in both: "Indexing…" appears once, memory does not double (Task Manager).
- Enter on the name row moves to the results; Tab takes the first tag.

## Lane S
### Hand-check for Julian

- After P7's index budget is on `dev`: an elevated session that searches Home, `C:\` and `X:\`, with CPM and Seelen UI open. Neither should crash, and Task Manager should show Disk Atlas under about 1.5 GB.
- Quit after a long session (a whole drive measured): the window closes at once and the log has no `timed out waiting on app_will_quit`.

- Sidebar › Disks lists both Lexar NM790s and the ADATA, elevated and not, each Lexar with its letter in the detail column.

### Hand-check for Julian (S2)

- Ctrl+N: the new window sits 24 px down-right and shows the same folder; opening an image in one window leaves the other where it is; closing one window while a copy runs does not ask, closing the last one does.
- From a terminal: `disk-atlas.exe --new-window C:\Windows` opens a second window in the running app; `disk-atlas.exe --pick ...` prints to that terminal; a plain launch from Explorer shows no console, debug build included.
- A HEIC or AVIF photo once P2 wires the fallback (needs the HEIF/AV1 extensions from the Store).

### Hand-check for Julian (S3, once the app side lands)

- Eject the ADATA (USB) from the sidebar with Explorer showing a folder on it: the message names `explorer.exe`; close it and Eject succeeds and the row slides out.
- An SD card or USB stick: plug in, the row appears within 2 s; Eject.
- A DVD drive if any: empty shows "No disc", Close tray works, a data disc opens.

### Hand-check for Julian (S8 part c)

- Tag a JPEG in Explorer (Details tab: Tags "Red", 3 stars) while Disk Atlas is closed, then open its folder: within a second or two the row gets a red dot; Properties shows 3 stars.
- A Mac disk or image with Finder-tagged files: the rows show the tag colours.

### Hand-check for Julian (S8 part b)

- Properties of a JPEG: pick a label, 3 stars, type a comment with spaces, Enter. Explorer's Details tab shows the tag, 3 stars and the comment. Properties of a `.txt`: pick a label; the line says the file cannot store it, and the list row still shows the label.
- Set a rating in Explorer on a labelled JPEG, then open Disk Atlas' Properties on it: the new rating shows (file newer wins).

### Hand-check for Julian (S7 part c)

- On the iPhone: Media › Downloads, New folder (Ctrl+Shift+N) makes "New folder"; drag a host folder of a few files onto it: footer progress, toast "Copied N items to Media"; the files show with their host dates. Cancel a big file mid-way: no half file on the phone. Delete the folder: "Delete “New folder” from Media? This cannot be undone.", then it is gone (check in the Files app too).
- Apps › VLC (or any File Sharing app): drop a video into it; VLC shows it. Delete it from there. New folder on the Apps list itself says "Choose an app's folder first".
- With Apple Devices uninstalled or its service stopped: the WPD "Apple iPhone" row shows "Photos only. Install Apple Devices…".

### Hand-check for Julian (S7 part b)

- With the Apple Devices app installed: plug in the iPhone, unlocked. One row "<name>" with a phone glyph (no second "Apple iPhone" row); Media shows DCIM and Downloads; a photo opens in Quick Look and copies to the Desktop; Apps lists the File Sharing apps and each opens its Documents.
- Lock the phone, unplug it, then plug it back in while it is locked: the row says "Unlock <name>". Unlock it and the Media and Apps rows appear within about 5 s.

### Hand-check for Julian (S6, once part b lands)

- A locked phone shows "Unlock <name>"; unlocking (File transfer) swaps in its storages within about 5 s. Unplug: the row goes and an open listing shows Disconnected.

- An Android phone over USB (file transfer mode, unlocked): it shows under Disks with a phone glyph, its storage opens, DCIM lists, a photo opens in Quick Look and copies to the Desktop. A camera in PTP mode the same way.
- Writes on the phone: New folder in Download makes "New folder"; drag a host folder with a few files onto it, the footer shows progress, Cancel mid-way keeps finished files and leaves no half file; Delete asks "… This cannot be undone." and the folder goes. A camera card that says read-only greys those menu items.

### Hand-check for Julian (S5 part a)

- Double-click a zip in Downloads: it opens as a folder, the breadcrumb shows the archive glyph, Back and Up leave it. A password 7z asks once and opens.
- Right-click a zip: Extract here, then "Show" in the toast selects the result. Compress… a folder as 7z with a password, then open it (asks once).
- Inside a zip, drag a file onto the Desktop row in the sidebar: it is copied there. Drag a file from Explorer onto a zip row: "Add to a new archive" opens; the old zip is unchanged.
- File times inside a zip match what Explorer's zip view shows.

### Hand-check for Julian (S4, once S5 shows archives)

- A RAR5 and a non-solid RAR4 file from the wild (with folders and non-ASCII names) list and open; a solid RAR4 says plainly that it is not supported.
- A fresh clone builds on a machine with CMake installed; without CMake, `cargo build` fails in `disk-atlas-libarchive-sys` with CMake's message.
