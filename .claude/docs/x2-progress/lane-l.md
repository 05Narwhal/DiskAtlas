# Lane L progress (X2: the look)

Worktree `.worktrees/lane-l`, branch `lane-l-look`. Plan: `.claude/docs/x2-lanes.md`. Spec: `design/x2-look-reach-preview.md` section 2.

## L1: theme engine and glass (2026-11-18, Sonnet)

### Done

- `theme/data.rs`: `ThemeData` (meta, colors, glass, shape, density, fonts, icons, syntax, warnings), the `theme.toml` reader and its validation (clamps, bad colours fall back to the base, unknown keys reported, contrast warning below 4.5:1, `extends` to depth 4 with loop detection, ids restricted to `[A-Za-z0-9_-]`, theme file at most 64 KB, fonts at most 4 files of 8 MB with a font header, icons at most 64 files of 256 KB that must parse with `usvg`, only icons that exist are replaced). Built-in `day` and `night` are `assets/themes/<id>/theme.toml`, embedded with `include_str!`; a test proves they equal the compiled-in palettes.
- `theme/library.rs`: `Library` global (built-ins plus `<config>/themes/<id>/`), `scan`, a signature of mtimes and sizes, and `watch`: a 1 s poll on the background executor that re-reads only when the signature changed and installs the result on the UI thread (no watcher dependency).
- `theme/mod.rs`: `Theme` now carries `colors`, `glass`, `transparency`, `shape`, `density`, `syntax`, `id`, `name`, `warnings`. `apply_setting` picks the theme of the slot (`theme.day` / `theme.night` settings keys, family prefix `theme.`; `theme` stays System/Light/Dark, so saved settings migrate untouched). Every change cross-fades the palette over `motion::QUICK` (instant with reduced motion). `refresh_backgrounds` calls `Window::set_background_appearance` on every window, so the Transparency switch and a live theme change need no restart (it exists in GPUI 0.2.2).
- Glass: window blur only when theme `glass.enabled` and `window_blur` and the Transparency setting (the existing `window_material` key, relabelled) are all on. New windows read `theme::window_background(cx)`. The built-ins ship `glass.enabled = true` since L7: L1 changes no layout and the chrome alphas are not applied anywhere yet. L7 turns glass on and applies `sidebar_alpha` and friends.
- Fonts: `fonts::activate` registers a theme's font files once (hash dedupe), falls back to the bundled face per role if a family is missing, and returns notes. `ui_font()` and `mono_font()` read the active family, so no call site changed.
- Icons: `assets::set_overrides` makes the active theme's `icons/*.svg` win in `Assets::load`. GPUI caches rasterised SVGs by path, so an already-drawn icon may keep its picture until restart (said in `docs/themes.md`).
- Settings › Appearance: theme cards (mini preview in the theme's own colours, one row for the light slot and one for the dark slot, selected outline fades in, keyboard focus per card, Enter and Space), the notes of the active theme and the folders that failed to load, "Open themes folder". Picking a theme of the other slot switches Light/Dark so the pick shows at once. The Transparency row is the old `window_material` setting.
- `docs/themes.md` written.
- Wired into components with no call-site change: `density.row_height` and `density.sidebar_row` (through `scale::Density`, whose Compact and Roomy steps are offsets of them; built-ins hold today's 30 and 28).
- Tests: `theme::data` (embedded themes equal today's look, overrides apply, hostile values, unreadable and looping themes, depth cap, hex strictness, contrast warning), `theme::library` (scan with broken, huge, reserved and stray folders; signature follows edits; icon and font checks).
- New dependency (rule 7): `toml` 1.x (MIT OR Apache-2.0, already in `Cargo.lock` through GPUI's tree). Used as a plain table, no serde derive.

### Not done, and why

- **Literal sweep**: colour literals in `components/` and `views/` are already gone (2 `rgb(` in `log_console.rs`). The sizes go through `scale::{space, radius, size}` and `theme::metrics` consts, not theme fields: hundreds of sites. L2 to L7 move each screen onto `theme.shape` / `theme.density` as they redesign it; only the two row heights are live so far. `shape.*`, `density.bar_height`, `tile_gap`, `scrollbar*`, `fonts.size*` and `glass.*_alpha` are parsed, clamped and carried in `Theme`, but no component reads them yet. `syntax` is ready for P1.
- Built-in `density.bar_height` is the spec's 36 (the command bar L2 builds), not read yet. Spec's 24/26 for row and sidebar row were not used: today's look is 30/28 and L1 changes no layout. L2 and L7 move the numbers.
- The OS reduce-transparency setting is not read (GPUI exposes nothing; Windows needs `unsafe` WinRT). Left as an ask for lane S if wanted.
- Windows 10 acrylic lag was not measured (Windows 11 machine). Glass is off in the built-ins, so nothing lags by default.

### Asks for other lanes

- Lane S: none required for L1. Optional: reduce-transparency read (see above).
- Lanes P and S: add new colour tokens to the theme files (`assets/themes/*/theme.toml`) and the two palettes in `theme/colors.rs` together; `Colors::set` needs a key per field. `Syntax` already exists for P1.

### Surprising

- `scale::Density` was never read from the `density` setting (every call uses `Density::default()`), so the existing Row height setting does nothing today. Not fixed here.
- Python rewriting files on this machine converts LF to CRLF; the repo's files are CRLF in the working copy (autocrlf), so that is fine. Use scripts in the scratchpad, not `python -c` with quotes, because the shell hook mangles them.

### Hand-check for Julian (after all lanes merge)

- Settings › Appearance: two rows of theme cards; click Night then Day; the whole window cross-fades; Light/Dark switches when the card is for the other slot.
- Drop a copy of `assets/themes/night/theme.toml` into `%APPDATA%\DiskAtlas\themes\mine\`, set `extends = "night"`, change `mark`; it appears within a second and the colour changes as you save.
- A broken `theme.toml` shows a note in Settings, never a crash.
- With a glass theme (`[glass] enabled = true`), the Transparency switch turns the window blur on and off live. On Windows 10, check resize lag.

### Checkpoint

fmt, clippy `-D warnings` and `cargo test --workspace` (1162 lib, 914 app) pass. Dark and light screenshots of Settings > Appearance checked. `dev` fast-forwarded to `84b42ca` on 2026-11-18. Other lanes: rebase on `dev` to get the theme engine. L2 is next.

## L2: caption, command bar, top of window (2026-11-18, Sonnet)

### Done

- Caption: gear (a real eight-tooth cog, `assets/icons/gear.svg`), Min, Max, Close. The list/grid buttons, pin and full screen are gone from the main window (F11 and the View menu remain). `window.main.on_top` is no longer read (key kept so saved files load). Aux windows (Quick Look) keep their pin and full screen.
- Command bar: 36 px (`density.bar_height`), 28 px buttons (`size::BAR_BUTTON`), 4 px gaps. Chevron at the right end collapses it to a 6 px strip (`size::REVEAL_STRIP`); a click on the strip opens it. Height and opacity animate with `Disclosure`; saved as `command_bar.collapsed`. `Explorer::bar_slot` builds it, and `app.rs` draws it over the space map too (item 9; the title bar and path field were already there).
- Storage header: chevron collapses the bracket row, labels and legend (name, size line and bar stay); animated, saved as `disk_view.header_collapsed`.
- Focus rings (item 1): GPUI 0.2.2 has no focus-visible, so `theme::keyboard_input` / `keyboard_only` / `track_input` track whether the last input was a key. All 20 `.focus(...)` styles on buttons and panes use it; the root of the main window and of aux windows has the tracker. The three hex-input boxes in `views/bytes.rs` still show their ring on click (they are text inputs).
- Path field (item 6): the cause was that nothing listened for blur. It now closes on blur (`cx.on_blur`), on a click outside (`on_mouse_down_out`) and on Esc (already there). Width max 480 px (`metrics::PATH_FIELD_MAX_WIDTH`); the search field keeps its width.
- Checks: fmt, clippy `-D warnings`, `cargo test -p disk-atlas` (914) pass. Dark screenshot of the main window checked, with the bar collapsed and reopened.

### Not done

- Scrollbar widths (item 30): the app draws no scrollbar of its own, so there is nothing to size. `density.scrollbar*` stays parsed and unused until a scrollbar exists.
- Storage header collapsed form keeps the full-height bar, not a 4 px one; the legend and labels fade and shrink.
- The crumbs coming back after the path field closes is instant, not animated.
- No light screenshot (not a checkpoint unit); L3 checkpoint covers both.
- Command bar still builds `Press::Collapse` from the space-map copy through the explorer's menus, so its New/Sort act on the explorer's folder.

### Asks / surprising

- To run a second copy beside another lane's instance, pass any `--flag` (e.g. `--shot`); a plain launch forwards to the running one and exits.
- Hand-check for Julian: click Settings switches with the mouse (no ring) and Tab to them (ring); click outside the path field while editing; collapse the toolbar and the disk header, restart, state persists; space map shows the command bar.

## L3: sidebar (2026-11-18, Sonnet)

### Done

- Order: Disks, This computer, then Pinned, Cloud and apps, Labels. Home and the Recycle Bin (Trash) are entries in `pinned` (`home:`, `bin:`), so they unpin and reorder like any pin; the fixed bottom Recycle Bin row is gone. Migration once (`sidebar.pins_v2`) puts them at the top. "Restore default pins" is in the pin menu and in a right-click on the Pinned heading (`pins::restore`, `Known::DEFAULT_ORDER`).
- Width: 8 px handle inside the sidebar's right edge, drag 180 to 420, double click resets, saved as `sidebar.width` when the button goes up (`sidebar::persist_width`; the dragged width is a process-wide global so every window follows). The storage bar reads it too.
- Icons: 15 new `ui_*.svg` (`folder_pin`, `pictures`, `music`, `videos`, `recycle_bin`, `recycle_bin_full`, `disk_internal`, `disk_external`, `usb_stick`, `sd_card`, `optical`, `phone`, `camera`, `disk_image`, `network`). Pins use the known folder's glyph (`pins::known_dirs`: shell names on Windows, `user-dirs.dirs` on Linux, home subfolders on macOS), else `folder_pin`. The same glyph shows on that folder's row and tile in a list (`known_children` once per paint). Disks: `disk_icon` from group, removable, size and name; drive rows and disk headings carry it.
- Tests: migration, restore, cap, XDG parsing, width clamp and hostile text, disk glyph choice.
- Checkpoint: fmt, clippy `-D warnings`, `cargo test --workspace` pass. Dark screenshot checked (`shots/l3-dark.png`).

### Not done

- Light screenshot (the OS was dark; not switched). Drag resize not exercised by the screenshot tool (no drag command): the code is checked, Julian should try it.
- `recycle_bin_full` exists but is unused: whether the bin has items needs a disk read; the row shows the empty glyph. `network` is drawn nowhere yet (no network source). `camera`, `phone`, `sd_card`, `optical` are chosen from the device name until S3 gives bus types.
- Pins that are two known folders with the same name get the parent in brackets as before.

### Hand-check for Julian

- Drag the sidebar edge; double click resets; restart keeps the width; a second window uses it.
- Unpin Home, Restore default pins brings it back at the top. Drag Recycle Bin below Desktop.
- Light mode glyph colours of the new icons.

## L4: the list (2026-11-18, Sonnet)

### Done

- Column resize (item 24): `state/columns.rs` (`ListKind` Host/Disk/Results, `Col` Modified/Size/Resource/Kind, clamp 48 to 640, saved as `columns.<kind>.<column>`, new family prefix `columns.`; a dragged width is a process-wide global until the button goes up, `app.rs` follows and persists). The handle sits in the gap before each header cell (`file_row::resizable`); drag left to widen. Double click fits the column to the widest value among the rows drawn last (`Explorer::fit_column`). Name stays flexible, minimum now 120 px (`COLUMN_NAME_MIN`). Folder column in results is still flex. The old fixed `COLUMN_MODIFIED/SIZE/RESOURCE_FORK/KIND` consts in `theme/mod.rs` are unused now.
- Ellipsis and tooltips (23, 24): Modified and Kind cells truncate; Size text truncates inside its cell; a cut name, Modified, Kind or cut result folder path shows its full text in a tooltip (measured per visible row against the width; the Name width comes from a probe in the header, like the Folder width). Storage bar labels narrower than 44 px are left out and every label has a tooltip with name and caption. Sidebar disk row name now truncates.
- Label menu (19): filled colour dots, check at the right end on the shared label of the selection (`RowFacts.label`, `MenuItem::dot`), Clear label keeps its glyph.
- Folder look (31): Settings > Appearance "Show contents on folder icons", off by default; gates the picture fan on folder tiles in the icon view (`folder_contents`).
- Tests: width parsing and hostile text, family key. fmt, clippy `-D warnings`, `cargo test -p disk-atlas` (922) pass. Dark screenshots checked: list header, fit by double click, Label submenu.

### Not done

- Drag resize was not exercised (the screenshot tool has no drag); the double-click fit was. Light screenshot not taken (L5 checkpoint).
- Grid (icon) view tile names and the details pane were not looked at for overflow. Narrow partition labels were checked by code only (no readable disk here).
- Header cell dividers show on hover as a line; no fade animation (hover style only).
- Aux windows do not persist a dragged width on mouse up (main window only).

### Hand-check for Julian

- Drag each header divider; restart keeps widths per view kind (folder, disk, search results). Double click a divider fits it. Hover a cut name or path: tooltip. Right click > Label: dots, check on the current label. Settings > Appearance > Show contents on folder icons with the icon view at 96 px or more.

## L5: More menu, Properties, log window (2026-11-18, Sonnet)

### Done

- "More" menu (item 20): Copy name, Copy path in quotes, Duplicate (Ctrl+D, `copy_into` KeepBoth beside the original, undoable as a copy), Open in terminal (Windows Terminal, else PowerShell with the folder as an argument; `open -a Terminal`; `$TERMINAL` or `x-terminal-emulator`; `ops/launch.rs`, no `unsafe`), Checksum… (opens Properties, where the Checksum section calculates), Hide or show (Windows: `attrib +h/-h`; Unix: dot rename after a prompt), Select all of this kind (`Listing::select_same_kind`). Items that cannot act are greyed with a reason ("Only for files on this computer", "Pick one file"). "Open in new window" is not added: wait for S2 on `dev`.
- Properties (item 17): `state/meta.rs` has `MetaProvider` (`id`, `applies`, `rows`), `MetaProviders` global, `register`, `register_builtin`. `SectionId::Provided(key)` carries a provider's section; the window runs each applying provider on the background executor, after the Image details, for a file on this computer; collapse is saved with the other sections (keys in `PROVIDED_IDS`: media, document, labels). Media (P3) is wired: `preview::media::facts_of(&Probe)` through ffprobe. Values longer than 120 characters fold to two lines with More / Less.
- Log window (item 32): measured GPUI `list` so wrapped lines never overlap; Wrap chip (on by default); dim timestamp and crate-relative `file:line`; message in the level colour through new tokens `log_error` to `log_trace` (both palettes, both theme files, `docs/themes.md`); click selects a line, Ctrl+C copies it; chips are tab stops with the keyboard-only ring (Enter/Space click through GPUI).
- Tests: `ops::launch` (3), `log_console` split (2), provider registry and media name check (2), collapsed round trip with a provided key (1); menu tests updated. fmt, clippy `-D warnings` and `cargo test --workspace` pass. Dark screenshots: log window and the More submenu (`shots/l5-log-dark.png`, `shots/l5-more.png`).

### Not done, and why

- **MD5 and SHA-1 checksums** (spec lists them): the Checksum section still hashes SHA-256 only. Needs `Phase::Done` to carry three digests, and `md-5` and `sha1` (RustCrypto, same family as `sha2`). Left for a follow-up in L5's area; copy buttons exist as the row's right-click Copy.
- **Properties header redesign**: the header already has tile, name, kind and size line; the name is **not editable**, and no thumbnail yet.
- **Labels, rating and comment section**: not built (no rating/comment store exists; S8 owns it). Its key `labels` is reserved in `PROVIDED_IDS`.
- **Document provider** (P4/P5): reserved key `document`; they register a `MetaProvider`.
- Light screenshots and a Properties screenshot were not taken (Media needs ffmpeg beside the app).
- Log lines: the "Follow" scroll uses `scroll_to_reveal_item` on the last row; with Wrap on very long bursts it was only checked on a few lines.

### Asks for other lanes

- Lane P: P3's Media section is already wired through `MediaMeta`. P4 and P5: implement `MetaProvider` with id `document` and `register` it in `register_builtin` (or at their own start-up).
- Lane S: S2 `Open in new window` goes into the More menu in `state/menus.rs` (search `host_ok`). S8 uses the `labels` key.

### Hand-check for Julian

- Right-click a file, More: each item. Ctrl+D copies beside the original ("name (2)"); Ctrl+Z undoes. Open in terminal opens in the folder. Hide or show toggles the hidden attribute (the item disappears when "show hidden" is off).
- Log window: long lines wrap; Wrap off clips; click a line then Ctrl+C; Tab through the chips.
- Properties on a video or song with ffmpeg beside the app: a Media section; a long value (a path list, a comment) folds with More.

## L6: customize toolbar and sidebar in place (2026-11-18, Sonnet)

### Done

- Toolbar model (`components/bar_items.rs`, pure, 6 tests): `Item` (Cmd, Divider, Space), saved as `toolbar.items` (`new,cut,...,|,~,preview`; `-` is an empty bar; absent is the default), `toolbar.labels` (`menus` default, `text`, `icon`). Hostile text: unknown keys, repeated commands and the selection-driven commands are dropped, 48 items at most. Insert, move, remove, palette.
- `Cmd` grew 13 commands (Preview, Undo, Select all, Quick Look, Properties, Hidden files, Space map, Refresh, Up, Back, Forward, Open in terminal, Duplicate) with keys, icons and actions; `Cmd::PALETTE` is the sheet's list. Preview is now an ordinary item (default: after a flexible space at the right); it can fall into the More menu at a narrow width like any other. The bar draws from the item list; selection buttons (wallpaper, rotate, ...) go before the first flexible space and fade in. Labels "Icon and text" gives every palette command its word.
- Edit mode (`components/customize.rs`): right-click the bar, "Customize toolbar...". Items get a light outline, a hover "x", drag to reorder (`DragBarItem`), a sheet slides down (height and fade with `Disclosure`) with a tile per command plus Divider and Flexible space, the Show choice, Restore defaults, Done. Tiles drag in (`DragTile`) or click to add at the end; a command already on the bar is dimmed; dropping a bar item on the sheet removes it. Esc or Done leaves. Every change saves at once.
- Sidebar model (`state/sidebar_layout.rs`, pure, 4 tests): `Section` order in `sidebar.sections` (default saves nothing, a missing section is put back), `sidebar.hidden` (`s:<section>`, `d:<device path>`, `h:<root>`, `p:<pin>`, `c:<path>`, comma and percent escaped, 512 at most).
- Sidebar edit mode: right-click any heading, "Customize sidebar..." (the Pinned heading menu has it too). A strip (Customize, Restore, Done) opens above the list; each section gets an eye and a grip (drag to reorder; the section under the drop point takes it), each disk, place, pin and cloud row an eye. Hidden things dim in edit mode and are left out otherwise; View > "Show hidden sidebar items" (`sidebar.show_hidden`) shows them dim.
- Icons: `back`, `forward`, `eye`, `eye_off`, `terminal`, `space_map`, `grip`.
- Checkpoint: fmt, clippy `-D warnings`, `cargo test --workspace` (1162 lib, 972 app) pass. Dark and light screenshots of the toolbar edit mode and the sidebar edit mode checked (`shots/l6-*.png`).

### Not done, and why

- **Drag was not exercised** (the screenshot tool has no drag). The click paths (tile click adds, Show choice, eye toggles, Done, Esc, menus) were. Julian should drag.
- **Poof fade on remove, and the gap opening under a drag** are not animated: a removed item is gone at once, and the drop target shows the `drop_style` outline instead of a moving gap (GPUI's `drag_over` style cannot animate). Sections, rows and the sheet do animate.
- **Keyboard reorder** of bar items and sections: tiles, chips, eyes and remove buttons are tab stops with the keyboard-only ring and Enter/Space; moving an existing item by keyboard is not built (remove it and add the tile where wanted).
- **Compress, Extract, New window, Redo** are not in the palette (no action yet; S4/S5/S2 add them to `Cmd::PALETTE`).
- Eye tooltip may show the old wording until the pointer leaves (the tooltip text is captured when it opens).
- The space map's copy of the bar uses `bar_slot` too, so it follows the customization, but Esc there is handled only inside the explorer view (Done works everywhere).
- Hidden-row keys use the device path of a disk; if a disk's path changes (a USB stick on another port) it shows again.

### Asks for other lanes

- S2/S4/S5: add `Cmd` variants for New window, Compress, Extract in `components/command_bar.rs` (`key`, `from_key`'s EVERY list, `icon`, `name`, `action`, `PALETTE`).
- L7: the sheet, edit header and chips use `colors.raised`, `line`, `field`; give them theme alpha in the glass pass.

### Hand-check for Julian

- Right-click the toolbar > Customize toolbar...: drag a tile onto the bar between two buttons, drag a bar button to reorder, drag a bar button onto the sheet to remove it, pick Icon and text, Restore defaults, Esc. Restart: the bar is as you left it. A narrow window: the rightmost items go into More.
- Right-click a sidebar heading > Customize sidebar...: drag a section by its grip, hide a section and a few rows with the eye, Done; View > Show hidden sidebar items shows them dim; Restore brings everything back.

### Checkpoint

fmt, clippy `-D warnings` and `cargo test --workspace` (1162 lib, 977 app) pass after rebasing on S2. `dev` fast-forwarded to `06fefa0` on 2026-11-18. S2 is on `dev` now, so the "Open in new window" item of the More menu (L5 ask) can be added; L7 is next and rebases first.

## L7: glass pass, items 27 and 28 (2026-11-18, Sonnet)

### Done

- Items 27 and 28 (screenshots: Settings > Keyboard key chips, Settings > Label names): value buttons were heavy filled boxes flush right with ragged widths. Now outlined (`colors.line`), minimum width 64, hover fills with `field`; Reset stays a ghost button; each key and label row has a vertical pad and a hairline divider. Checked by screenshot (`shots/l7-keys.png`). Julian gave no comment with the screenshots, so this reading of "looks bad" is my guess.
- Glass: `theme::shown_colors` gives the drawn palette the theme's alphas when glass and the Transparency setting are on: `chrome` x `sidebar_alpha` (window root, so sidebar, bars and aux windows show the blur), `sheet` x `list_alpha` (content), `raised` x `menu_alpha` (menus, popovers, the customize sheet). Applied at install, settle and during the cross-fade, so the Transparency switch and theme changes still need no restart. Built-ins (`day`, `night`, and the compiled fallback) now ship `glass.enabled = true`.
- Checkpoint: fmt, clippy `-D warnings`, `cargo test --workspace` (1162 lib, 977 app) pass.

### Not done, and why

- **Blur not seen**: the screenshot tool does not capture what is behind the window, so the dark capture shows only the tint. Julian should look at it live, in dark and light, and on Windows 10 for resize lag. If a screen reads badly over a bright wallpaper, raise the alphas in the theme files.
- No light screenshot (the OS stayed dark).
- **Per-surface restyle not done**: no one-pixel highlight edge on menus and tooltips, no `shape.*` radii read by components, tooltips and toasts not given alpha. Menus, Settings, Properties, log, picker, space map and Quick Look get the glass only through the three colours above.
- **Motion pass against X1 section 9 not done.**
- All of the above is the rest of L7; the unit needs another session.

### Hand-check for Julian

- Night and Day: sidebar, bars and menus should show the desktop through them; Settings > Appearance > Transparency off makes everything opaque at once.
- Settings > Keyboard and Label names: chips outlined, dividers between rows.

## L7, session 2 (2026-11-18, Sonnet): rest of the glass pass

### Done
- `Theme::edge()`: a one-pixel highlight rim (white alpha on glass, `line` without glass). Menus, tooltips and toasts use it.
- Radii from the theme's `shape`: menus and toasts `radius_large`, tooltips `radius`. Tooltips and toasts take the `menu_alpha` through `colors.raised`.
- Dark and light screenshots of a context menu (`shots/l7-menu-dark2.png`, `shots/l7-menu-light.png`): rim and radius show, both read well.
- Checkpoint: fmt, clippy `-D warnings`, `cargo test --workspace` pass (982 app tests).

### Not done
- Other components (rows, fields, sheet) still use `scale::radius` constants, not `shape.*`. Left: no visible change at built-in values; do it when a theme changes radii.
- Motion pass: menus and toasts already animate (entrance, exit); I did not re-audit every L surface against X1 section 9.
- Blur itself is not captured by the screenshot tool; Julian checks live.

### Hand-check for Julian
- Right-click a file in Night and Day: the menu has a light rim and shows the desktop through it. Tooltips and toasts likewise.

## L7, session 3 (2026-11-19, Sonnet): radii, light screens, motion audit. L7 complete.

### Done
- `shape.*` radii are live everywhere: `scale::radius` is now functions (`mark()`, `row()`, `field()`, `well()`, `sheet()`) fed by `radius::set_shape` at theme install (small, radius, radius+2, large, large+2; built-ins give today's 4/6/8/10/12). All 94 call sites moved.
- Light screenshots checked: main, Recycle Bin, picker, space map, Quick Look, View menu (`shots/l7-*-light.png`). Fixed what they showed: the Recycle Bin rows ignored their column widths (header and values misaligned; rows now `w_full`, cells truncate inside their padding, widths 30/30/24/16).
- Motion audit against X1 section 9: no literal animation durations outside `theme::motion` (only timers and timeouts); every L surface animates through `motion`/`Disclosure` as recorded in L2 to L6.
- fmt, clippy `-D warnings`, `cargo test --workspace` pass.

### Not done
- Blur is not captured by the screenshot tool; Julian checks live (Win 10 resize lag too).
- Gaps carried from L6: drag was never exercised by tool; poof fade on remove; keyboard reorder.
- Recycle Bin long paths clip without an ellipsis glyph (GPUI shows none inside this cell); a tooltip would be the next step.

### Hand-check for Julian
- Light mode: Recycle Bin columns line up; menus have a rim. Try a theme with different `[shape]` radii: rows, fields and the sheet follow it live.
