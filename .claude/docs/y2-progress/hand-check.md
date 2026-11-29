# Y2 hand-check (Julian), items 1–29

All six lanes are on `dev`. Details and caveats per item are in `lane-<letter>.md`. Check each in dark and light.

**Behaviour change (own line): "Enable writing" is hidden until Settings → Experimental features is on.** HFS and HFS+ show it today. With Experimental off every foreign volume is read-only and no write path is reachable; on, "Enable writing" per volume with the modal each time. (item 15, lane H/U)

| # | Check | Lane |
|---|---|---|
| 1 | HFS/HFS+ writer safety: only on images/scratch disks, never your real HFS+ disk. Partition edge cases are covered by tests; `fsck.hfsplus` in WSL is the checker (see lane-h H2). | H |
| 2 | Docs site shows the new format support (preview link from Z2). | Z |
| 3 | This computer rows: long names end in an ellipsis, text never clips ("Lexar SSD NM790 4T"). | B |
| 4 | Disks section rows: same. | B |
| 5 | Tab hover rect is centred on the tab. | T |
| 6 | Drag a tab past the window edge: a following pop-up, becomes a window on release (Windows only; macOS/Linux keep Y1 behaviour). Also: wheel over tabs, merge into another window via the ghost (not driven), Esc while in a text field. | T |
| 7 | Click empty space or padding in the path box: path becomes an editable field; dragging the same space still moves the window; crumbs still navigate. | L |
| 8 | Settings row dot ("New windows open at") centred. | U |
| 9 | Font preview text centred in its box. | U |
| 10 | Settings at narrow widths (down to the new minimum): rows wrap or become a dropdown, nothing cut off. | U |
| 11 | Themes section is gone from Settings. | U |
| 12 | Accent picker: the "Selected item" pill keeps its size across colours; the window blur does not drop out while choosing. | U |
| 13 | Storage bar: coloured kinds, legend, hover size and share; Suggestions with Open and Clean up (Temporary files, caches, Recycle Bin). Clean up goes through a modal. **Open decision:** the 12 kind tints fail the dataviz validator (they are the file-icon colours) – keep, or give the bar its own palette (lane-b B3). Temp measuring is capped at 8 s ("at least"). | B |
| 14 | Settings → General → System integration: "Open folders with Disk Atlas" on turns on the folder handler (`ii .` in a new shell); off restores it. Linux (`xdg-open .`) tested in WSL; macOS (`open .`) written blind, not driven. | U |
| 15 | Experimental features toggle exists, off by default, gates "Enable writing". | U/H |
| 16 | Tab overflow: drag area beside tabs, ellipsis titles, arrows and a snapping scroll strip, animated. Wheel, drag-to-edge and light theme not driven. | T |
| 17 | Inactive tabs darker, active lighter and joined to the toolbar. | T |
| 18 | Tab icon is the folder's own icon (Home, Documents, drive…). | T |
| 19 | Change sidebar/preview/column width, view mode, sort, icon size, hidden files or preview in one window: other open windows stay as they are, the next new window gets it. Settings → "Show hidden items" no longer changes open windows. | L |
| 20 | Disk bar expansion is per window and not saved (closed by default). | L/B |
| 21 | Column divider drag: only that column changes, the rest move; sideways scroll (Shift+wheel) with the header following; double click on a divider fits. | L |
| 22 | Settings → Keyboard: "Quick Look full screen" (F11; Ctrl+Cmd+F on the macOS preset); toggles in Quick Look. | L |
| 23 | X: "Server & Data" from This computer and from Disks both load the storage bar. | B |
| 24 | Copy/move into a folder with clashes: Replace / Skip / Let me decide, then the per-file chooser, as Windows. Thumbnails in the chooser and undo of a Replace restoring the binned file are not done (lane-d D3). | D |
| 25 | Hold a drag over a folder: it opens after the delay. | D |
| 26 | Delete a search hit (Delete and Shift+Delete): it leaves the results at once and stays gone. | L |
| 27 | Drag onto the sidebar Recycle Bin row (flash outline): item goes to the bin; rows of a writable HFS+ disk go to that disk's own bin (most recently used `.Trashes/<uid>`). | D/H |
| 28 | Drag: selected items gather into one stack on grab and spread out on release. | D |
| 29 | Light-theme Settings cards visible; "Start with Windows" reads the real registry; light sidebar contrast (B4 option 1 or 2 still yours to pick, lane-b B1); hover tweens; paste into a writable HFS volume streams (image only); `copy_out` with 4 workers within about 1.0x of robocopy /MT. | U/B/H/D |

Things no lane could drive: macOS handler, tab merge through the ghost, thumbnails in the conflict chooser, the coloured segments on an indexed drive (Z2 shoots it).
