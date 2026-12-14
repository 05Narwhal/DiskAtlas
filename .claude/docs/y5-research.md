# Y5 research: features other file explorers have

Written 2026-12-14. Research only; nothing here is decided.

## How this was made

- Disk Atlas side: README.md, CHANGELOG.md top section, headings of `ui-design.md` and `design/r10-everyday.md`, plus keyword searches of `.claude/docs` (to check for tabs, bookmarks, bulk rename and so on). No source code read.
- Explorer side: fetched the project pages for Files, Spacedrive, Yazi, Double Commander, Explorer++ and superfile. The Files, Double Commander and superfile pages are thin (they link out to docs that were not fetched). ForkLift, Total Commander and Directory Opus pages returned 404, and Finder, Nautilus, Dolphin, OneCommander, Path Finder, Marta and Xplorer were not fetched at all. For those, the table below uses prior knowledge of the products and is less certain. Treat "who has it" as a guide, not a citation.
- Already planned (not recommended again, marked "planned"): Hop LAN transfer, column view polish, sidebar customisation, folders-first toggle, emoji in names, default file manager replacement, AutoPlay handling, Quick Look 3D isolation.

## What Disk Atlas already has (from the docs)

Tabs (Y1), pinned folders and cloud places in the sidebar, toolbar customisation, back/forward, editable path, breadcrumb, list and icon views, space map view, instant search with kind/size/date filters, Quick Look with bytes and details tabs, Properties with checksums, folder sizes and storage bar, copy/move/rename/new folder/Recycle Bin/undo, transfer window and queue, drag in and out, context menus, Settings, light and dark themes plus a theme format, labels/ratings/comments sync, disk images and archives as folders, encrypted volumes, burning, iPhone storage. Dual pane is a stated non-goal in X1 (`design/x1-explorer-parity.md`), not a gap by accident.

## Feature table

| Feature | Who has it | Disk Atlas |
|---|---|---|
| Tabs | Files, Explorer++, Finder, Nautilus, Dolphin, Double Commander, Total Commander, Marta, ForkLift, Path Finder, Directory Opus, Yazi | yes |
| Dual pane / split view | Double Commander, Total Commander, Directory Opus, Dolphin, Files, ForkLift, Path Finder, Marta, OneCommander, Explorer++ (partial) | no (X1 non-goal; worth revisiting) |
| Column (Miller) view | Finder, Files, OneCommander, Yazi, ForkLift, Path Finder | planned |
| Instant name search across a drive | Spacedrive, Directory Opus (indexed), Everything-style tools | yes |
| Search by file content | Dolphin (Baloo), Finder (Spotlight), Spacedrive (partial), Nautilus (Tracker) | no |
| Saved searches / smart folders | Finder, Dolphin, Nautilus, Spacedrive | partial (designed in M4, not confirmed shipped) |
| Quick Look / preview pane | Finder, Files, Explorer++, OneCommander, Yazi, Spacedrive | yes (strong) |
| Bulk / multi-rename | Total Commander, Double Commander, Directory Opus, Yazi, Finder, ForkLift, Path Finder, Dolphin | no |
| Directory sync / compare | Total Commander, Double Commander, Directory Opus, ForkLift, Path Finder | no |
| Duplicate finder | Spacedrive, Directory Opus, Total Commander (search), Path Finder | no |
| File tags (user, colour) | Finder, Files, Spacedrive, Path Finder, Dolphin | partial (labels/ratings synced; no free-form tags) |
| Checksums / verify | Total Commander, Double Commander, Directory Opus, Files (hash tab) | yes (Properties) |
| Split / merge files | Explorer++, Total Commander, Double Commander | no |
| Remote: SFTP / SMB / WebDAV / S3 | ForkLift, Path Finder, Total Commander, Double Commander (plugins), Nautilus, Dolphin, Marta, Spacedrive | no |
| Cloud places in sidebar | Files, Finder, Nautilus | yes (detected local sync folders; not a protocol client) |
| Built-in terminal / open terminal here | Files, Path Finder, ForkLift, Dolphin (panel), Windows Terminal context entry | no |
| Git status in listing | Files, Yazi, Dolphin (plugin), Path Finder | no |
| Command palette / quick actions | Files, Directory Opus, Marta, Path Finder | no |
| Quick jump to frequent / recent folders (like zoxide) | Yazi, Directory Opus, Total Commander (hotlist), Finder (Go to Folder) | no |
| Bookmarks for locations | Explorer++, Total Commander, Directory Opus, Dolphin, Nautilus | yes (pinned folders) |
| Live filter on the current folder (type to narrow) | Explorer++, Dolphin (Ctrl+I), Nautilus, Yazi, Directory Opus | partial (search is volume-wide; folder-only filter not confirmed) |
| Selection tools (select by pattern, invert, save selection) | Total Commander, Double Commander, Directory Opus, Explorer++, Yazi | no |
| Grouping and stacking by kind / date | Finder, Windows Explorer, Files, Dolphin, Nautilus | no |
| Per-folder view memory | Finder, Dolphin, Explorer, Nautilus | not confirmed |
| Custom columns and metadata (EXIF, ID3, dimensions) | Directory Opus, Files, Finder, Windows Explorer | no |
| Image thumbnails, video thumbnails | all GUI explorers | yes |
| Archive browse | Total Commander, Double Commander, Directory Opus, Finder (limited), Files | yes (wide format list) |
| Archive create / extract with options | all of the above, Marta, Files | partial (read; no writing, README) |
| Transfer queue with progress, pause, speed | Directory Opus, Total Commander, ForkLift, Files | yes (queue and window); pause / resume not confirmed |
| Conflict resolution with compare (newer, size, keep both, apply to all) | Windows, Finder, Directory Opus, Total Commander | not confirmed |
| Mac metadata and resource forks | Finder, Path Finder | yes (copy-out keeps them) |
| Read and write foreign filesystems natively | none of the above | yes (the product's edge) |
| LAN peer-to-peer transfer | Spacedrive (Iroh), Finder (AirDrop), Nearby Share | planned (Hop) |
| Backup / integrity tracking | Spacedrive | no |
| Scripting / plugins | Yazi (Lua), Double Commander, Total Commander, Directory Opus, Marta, Spacedrive extensions | no (M8 designed plugins for formats only) |
| Previews in terminal protocols, vim keys | Yazi, superfile | n/a (GUI app); optional vim-style keys: no |
| Drag-and-drop to other apps | all | yes |
| Folders-first, sort options | all | planned (folders-first toggle) |
| Sidebar customisation | Files, Finder, Nautilus, Dolphin | planned |
| Default file manager replacement | Files, Explorer++, OneCommander | planned |
| Disk usage map (treemap) | Dolphin (separate), Spacedrive (stats), WinDirStat, not in most explorers | yes (space map) |
| Undo of file operations | Finder, Nautilus, Dolphin, Files | yes |
| Trash browse / restore | all | partial (uses system Recycle Bin) |

## Ranked candidates Disk Atlas lacks

Effort: S under a day, M one to three days, L more. Ranking inside each group is by value to the person using the app. Items marked (planned) above are not repeated.

### Quick wins

1. **Live filter on the current folder.** Type to narrow the list in place, no search index involved; Explorer++, Dolphin, Nautilus and Yazi all have it, and users reach for it daily. S.
2. **Select by pattern, invert selection, select all of kind.** Total Commander and Explorer++ habit; works well with the existing instant name matching. S.
3. **Open terminal here (and copy path as command).** One context-menu entry that opens the user's terminal at the folder; Files, Dolphin and Path Finder have it. Must be refused on a disk image or foreign volume that has no host path. S.
4. **Recent and frequent folders list.** A "Go to" list (in the path field drop-down and Ctrl+Shift+G) fed by visit counts, like zoxide in Yazi or the hotlist in Total Commander. S to M.
5. **Command palette (Ctrl+Shift+P).** One box that runs any menu command by name. The menus already exist, so this is mostly a list and a fuzzy matcher; helps discoverability and keyboard users. S to M.
6. **Per-folder view memory (list/icons/sort/columns).** Finder and Dolphin do it; people on mixed folders (photos vs code) expect it. Confirm whether it already exists first. S.
7. **Conflict dialog with compare and "apply to all".** Shows source and target size and date side by side, with skip, replace if newer, keep both. Check what the transfer window does now. S to M.
8. **Group by kind / date / size in the list.** Finder, Explorer, Files, Dolphin. Reuses the kind classifier from R10. S to M.
9. **Split and merge files; verify a .sha256 / .md5 file.** Explorer++ and Total Commander. Small, and verify-against-file pairs with the existing checksum work. S.

### Worth a phase

10. **Bulk rename.** Pattern, counter, case, find/replace, regex, preview of results before applying, undoable. The single most missed feature in Explorer and Finder's weaker versions; Total Commander, Directory Opus, Yazi and Dolphin have strong versions. M.
11. **Duplicate finder.** Group by size, then sampled hash, then full compare, shown as results the user can act on (never auto-delete). The hashing and index machinery exists; Spacedrive and Directory Opus have it. On a foreign disk this is also a way to find what is wasting space. M.
12. **Dual pane (or split view).** Most requested feature of the power-user explorers (Total Commander, Double Commander, Directory Opus, Files, ForkLift). X1 ruled it out when tabs did not exist; with tabs and the transfer queue in place it is mostly layout and focus handling. Needs a decision from Julian since it reverses a stated non-goal. M to L.
13. **Free-form tags with colours, searchable.** Finder and Files tags. Disk Atlas already syncs labels, ratings and comments, so tags can ride on the same store (and HFS+ / APFS extended attributes on Mac volumes). M.
14. **Content search (text inside files).** Dolphin and Finder offer it. A ripgrep-style scan of the current folder or volume on demand, not an index, is enough to start; stream results into the existing search view. M.
15. **Folder compare and sync (preview, then copy/delete with confirmation).** Total Commander, Double Commander, ForkLift. Valuable for backing up to or from a disk image or a foreign disk. Use the existing copy engine and show a diff first. M to L.
16. **Metadata columns and sorting (EXIF date, dimensions, duration, artist, bitrate).** Directory Opus and Windows Explorer. Preview code already reads these; surface them as optional columns and in grouping. M.
17. **Archive create and extract-here with options.** Right-click Compress to ZIP / 7z / tar.gz, extract here / to a named folder. README shows archives are read only today. ZIP and tar first. M.
18. **Git status badges and a branch chip.** Files and Yazi. Useful for developers browsing project folders; needs care so it does not slow big listings (rule 11). M.

### Big bets

19. **Remote locations: SFTP, SMB, WebDAV (then S3).** ForkLift, Path Finder, Total Commander, Nautilus, Dolphin. Large reach, and fits "a file explorer that opens everything"; needs a provider on the engine side (a separate `atlas-` crate under rule 10), credentials storage and the transfer queue. L.
20. **Plugins and scripting for the app (not only formats).** Lua or WASM scripts for custom context commands, previews and columns, as in Yazi, Total Commander and Directory Opus. Needs a sandbox and an API that stays stable. L.
21. **Persistent index with offline drives and snapshots.** Spacedrive keeps disconnected drives searchable and can browse a frozen snapshot. Disk Atlas already saves search indexes, so searching an unplugged disk's last scan is a natural extension and suits people with many external drives. L.
22. **Backup and integrity tracking per drive.** Record when a drive was last verified and warn when a file exists on only one drive (Spacedrive's "last copy" warning). Depends on 21 and 11. L.
23. **Built-in viewer/editor for text, hex and images with edit.** Directory Opus and Total Commander (F3/F4). Quick Look already has Bytes and text; an editable text pane with save, including on writable foreign volumes, would be new for explorers. L, and rule 1 confirmations apply.

## Suggested order

If only one phase is spent: 1, 2, 3, 4 and 5 together as a "keyboard and navigation" round (about one week), then bulk rename (10) and duplicate finder (11). Raise dual pane (12) and remote locations (19) with Julian before any design work, since the first reverses a recorded non-goal and the second is the largest piece of new engine work on the list.

## Gaps in this research

- Not fetched: Finder, Nautilus, Dolphin, OneCommander, Path Finder, Marta, Xplorer, ForkLift, Total Commander, Directory Opus (404 or skipped). Their rows rely on memory.
- "Not confirmed" rows (per-folder view memory, conflict compare, pause/resume, folder-only filter) came from keyword searches of design docs; check the running app before building them.
