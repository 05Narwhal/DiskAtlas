# Lane Q progress

## Q1 (2026-11-16): Markdown rendered natively. Built, not yet seen in the running window.

Done:
- `pulldown-cmark` 0.13 (MIT, 0.13.6) added to the workspace and the app crate.
- `crates/app/src/preview/markdown.rs`: pure parser to `Doc` (headings, emphasis, strike, inline code, lists, task lists, tables, quotes, code blocks, rules, links). Nesting capped at 16 (deeper is flattened to text), 20 000 blocks, raw HTML kept as inert text. 7 tests, including 200 000-deep quotes.
- `crates/app/src/components/markdown.rs`: `render(id, &Doc, &Colors)` draws it; tokens only.
- `views/preview.rs`: for `.md` / `.markdown` the Preview tab gets a Rendered / Source control (two focus stops in the Tab ring); Rendered is the default; the parse is cached per generation.
- fmt, clippy `-D warnings` and the markdown tests pass.

Left (for a later Q session or the Q2 session's first minutes):
- **No screenshot yet.** `shot.ps1 -Title "Disk Atlas"` also matches the lane terminals titled "[G-E] Disk Atlas", and the largest match wins, so it once captured (and clicked in) lane E's terminal. Use a title that only the app has, or add a `-Pid` option, before the next UI check. Run `cargo run -p disk-atlas`, open a `.md` file, Space: check dark and light.
- Link click and its confirm dialog showing the URL (links are drawn underlined, not followed).
- Images (`![alt](path)` is shown as `[image: alt]`).
- "Remembered": Rendered / Source is kept only while the Quick Look window lives; a persisted setting is E2's Settings table, so Q should ask lane E for a key.
- Spec says "the preview pane in the main window"; the main window's details pane has no text preview, so only the Quick Look panel uses it. `components::markdown::render` is ready for any other host.
- Parsing runs on the UI thread (cached, input is at most 256 KB). Move it into the provider if a measurement says so.

Asks for other lanes: lane E, a persisted setting key for "markdown view: rendered/source" (optional).

## Q2 follow-up (2026-11-17, Julian's yes: option 1): owned popup window. DONE, seen running. Gate is ON.

Done:
- `components/html_pane.rs` (Windows): the worker thread creates an owned top-level popup (`DiskAtlasHtmlPreview`, `WS_POPUP`, `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`, `WM_MOUSEACTIVATE` returns `MA_NOACTIVATE`) with GPUI's window as owner, and builds the wry webview as the popup's child. The owner relationship gives z-order, hide and minimise for free. A 16 ms thread timer (250 ms while hidden) follows the owner: `ClientToScreen` + the last painted area × scale factor, clipped to the owner's client area, then `SetWindowPos` and `webview.set_bounds`; hides when the owner is minimised or hidden or the clipped area is empty; ends when the owner or popup is gone. The popup is destroyed on the thread that made it.
- `Area` carries the window scale factor; the clip arithmetic is the pure `place()` (3 tests: scaling, clip then hide, overflow).
- `HTML_WEBVIEW` is `true`. Windows-sys features `Win32_Graphics_Gdi` and `Win32_System_LibraryLoader` added.
- **Seen in the running Quick Look** (`.html` in Home): the page renders, script ran ("Script: on"), the remote image is blocked, the mouse wheel scrolls the page without activating the popup, Esc and the tab/Source/Rendered buttons work (popup hides on Bytes and on Source, returns on Preview/Rendered), moving and resizing Quick Look carries the popup (checked by window rectangles and the screenshot), minimise hides it and restore brings it back, closing Quick Look destroys it.
- fmt, clippy `-D warnings`, `cargo test --workspace` (768 + 1124) pass.

Left / known limits:
- **No light-theme screenshot** (the page area is the page's own colours; the bar around it is unchanged from Q1/Q2 and was only seen in dark).
- Keyboard focus never reaches the page (the popup is never activated, so Esc and Tab stay with Quick Look; links and text selection by mouse work). Revisit only if a page needs typing.
- The popup is square and does not fade or follow GPUI's rounded corners; a GPUI popover or tooltip over the body would be hidden under it. Quick Look has none today; any future host with overlays must call `HtmlPane::hide`.
- Window move lags by up to one timer tick (16 ms): visible as a slight trail in fast drags.
- Not built (as before): custom protocol for files inside a disk or image (relative CSS and images), link-open confirm, persisted Rendered/Source. Linux/macOS still fall back to source with a notice (no backend wired).
- Only the Quick Look window hosts it; the main window's details pane has no text preview (see Q1).

Asks for other lanes: none.

## Q2 first attempt (2026-11-17): HTML webview pane. Was blocked; superseded by the follow-up above.

Finding (stop-and-ask, x-lanes rule 10 / spec 4.1 "if a child webview cannot be placed"):
- `wry` 0.57.1 builds against GPUI's window handle (`gpui::Window: HasWindowHandle`, raw-window-handle 0.6): that part of *verify* passes.
- Creating it on the UI thread panics: wry runs a nested message loop and GPUI runs queued tasks inside it ("RefCell already borrowed"). Fixed: the webview lives on its own worker thread with its own message loop (`components/html_pane.rs`, Windows).
- **GPUI 0.2.2 on Windows presents through DirectComposition (`directx_renderer.rs`: `IDCompositionVisual`), which draws above child HWNDs.** Checked in the running app: the `WRY_WEBVIEW` child exists, is visible, has the exact bounds of the preview body (EnumChildWindows), and the window still shows only GPUI's dark surface. So a child webview cannot be placed over GPUI content on Windows.

Options for Julian (none built):
1. An owned top-level popup window (WS_POPUP, no activation) laid over the body, with the webview as its child; follow the parent on move/resize/minimise/focus. Works around DComp, costs window-sync code and has z-order and Alt+Tab edge cases.
2. Render HTML natively like Markdown (a small HTML subset: no scripts), no webview. Contradicts X3 but is cheap.
3. Patch GPUI to present with `CreateSwapChainForHwnd` (rule 10: needs Julian).
4. Drop HTML rendering; keep Source only.

State in the tree:
- `wry` 0.57 (Apache-2.0 OR MIT, released 2026) is a Windows-only dependency of the app crate (Cargo.toml comment). Linux/macOS return "not available yet" and show source: untested, no backend wired.
- `preview/html.rs`: `is_html_name`, `wrap` (CSP `<meta>` after the doctype; remote blocked until "Load remote content"), `allow_navigation`. 4 tests, including hostile input. Pure and independent of the webview, reusable by any option above.
- `components/html_pane.rs` + `views/preview.rs`: worker thread, Rendered / Source, "Load remote content" button, failure fallback to source with a notice. **Gated by `const HTML_WEBVIEW: bool = false` in `views/preview.rs`**, so HTML files behave as before.
- Not built: custom protocol for files inside a disk or image (relative CSS and images), hiding the webview while a menu or modal overlaps, link-open confirm, persisted Rendered/Source, fade motion (a native window cannot fade).
- fmt, clippy `-D warnings` and `preview::` tests pass. Not merged to `dev` (checkpoint skipped: nothing visible to screenshot).

Screenshot tooling: `shot.ps1 -Title "=Disk Atlas"` (leading `=` means exact match) is safe against the lane terminals. The app has no path argument yet, so to reach a file I put a test file in Home and used End then Space; remove such files afterwards.

## Q3 (2026-11-17): Image details in Properties. Built, not yet seen in the running window.

Done:
- `preview/exif.rs`: in-house, dependency-free reader over the first 1 MiB: JPEG (SOF size/depth, JFIF dpi, EXIF, XMP, IPTC), PNG (IHDR, pHYs, eXIf, iTXt XMP), WebP (VP8X, EXIF, XMP), TIFF and TIFF-based RAW (IFD0, Exif, GPS, SubIFDs). Groups Camera, Lens, Exposure, Date, Location, Software, Other; unknown tags show as "Tag 0x…". GPS to decimal degrees plus an OpenStreetMap URL. Every offset checked, IFD/entry/segment/text bounds, truncation-at-every-length and random-garbage tests. 5 tests.
- `state/facts.rs`: `SectionId::Image` ("Image details"), `Fact.hint` (raw tag, tooltip) and `Fact.heading` (group head), `FactLink::Url` ("Open in maps"), `image_item`. 1 test.
- `state/properties.rs`: the section is listed for every file (host or disk), loaded on the background executor after a 12-byte magic check, so non-pictures read 12 bytes and show nothing. Added to the collapsed-sections setting key list ("image").
- `views/properties.rs`: tag on hover, click copies the value (right-click menu as before), group heads.
- fmt, clippy `-D warnings`, 768 tests pass.

Left:
- **No screenshot.** Open Properties on a JPEG with EXIF in dark and light.
- The Details pane (`components/details.rs`) does not show the picture rows yet; `exif::Metadata::value_of` is test-only until it does. Plan: a Camera / Taken / Dimensions line in `fact_rows`, loaded like the Properties section.
- Spec items not done: audio/video container facts (no small crate chosen; spec says skip if none), HEIC/AVIF EXIF (ISOBMFF), CR3. Folder "counts and saved size" and the allocated size/alternate streams rows already exist in General/On the disk.
- Section expand/collapse motion is the existing Properties one; no new animation.

Asks for other lanes: none.

## Q4 (2026-11-17): Thumbnails. Built, seen running in dark (PNG, SVG, folder fan).

Done:
- `preview/exif.rs::embedded_thumbnail`: the JPEG in EXIF IFD1 or a RAW file's sub-IFD, as a slice (bounded, truncation-tested). Used for JPEG at edge 128 or less (only when at least 3/4 of the edge) and for RAW (CR2, NEF, NRW, ARW, DNG, ORF, PEF, SRW).
- `state/thumbnails.rs`: providers in order: disk cache, freedesktop cache (Linux, checks `Thumb::MTime`), embedded thumbnail, in-app decoders (raster, ICO/CUR via the `image` `ico` feature, ICNS through the lib's `Icns`, SVG through `resvg` 0.45 with no default features; SVG capped at 4 MiB), then `shell::thumbnail` for host files (video, PDF, Office, HEIF; Windows only; the stub returns None until W3). Folder tiles fan up to 3 child pictures (rotated, white mount) when the tile side is 96 px or more (icon view only); a custom folder icon wins over the fan. `Key.fan`, `Want.path/size` added; `Thumbnails::is_fresh` drives the fade.
- `state/thumb_cache.rs`: `<cache>/thumbs/<128-bit hash of path, edge, mtime, size>.png`, 256 MB cap, swept every 64 stores, oldest first; reads are size-limited (4 MiB), edge-checked, decoded with limits. In-house MD5 (RFC vectors tested) for freedesktop names. `state/search.rs` gained `cache_sibling`.
- Fade in on arrival: `IconTile::fresh` / `FileRow::fresh` (lane E's files, two small builder additions plus the animated `img`); motion is `QUICK` through `timing_for` (reduced-motion form).
- Dependency: `resvg` 0.45 (Apache-2.0 OR MIT, already in the lock through GPUI), `image` `ico` feature.
- fmt, clippy `-D warnings`, `cargo test --workspace` pass (789 + 1124).
- Seen running (dark): PNG and SVG thumbnails in the icon view, PNG served from the disk cache on the second launch, a folder with three pictures shows the fan.

Left:
- **Light-theme screenshot not taken** (thumbnails carry no theme colours).
- **Shell provider is wired but untested**: `platform::shell::thumbnail` is still W3's stub on `dev`; it works the moment W3's body lands. Ask for lane W: none beyond W3.
- HEIC/AVIF embedded EXIF thumbnails (ISOBMFF) not done; they go to the shell provider on Windows. macOS Quick Look provider: later, per spec.
- Cache is not keyed for files inside disks or images (no host path): those are decoded each time; the in-memory cache still applies.
- Fans are not cached on disk (they are cheap given cached children... only after those children are cached; first scan decodes up to 3 pictures per visible folder).
- SVG text is not drawn (no fonts loaded); freedesktop thumbnails are used only when their `Thumb::MTime` matches.

Asks for other lanes: none.

## Q5 (2026-11-17): Byte viewer additions, first half. Built, not yet seen in the running window.

Already there before Q5 (not touched): Ctrl+G Go to, selection with offset/length in the side column, Ctrl+C as spaced hex, structure overlay, integer/type-code/HFS-date inspector for 1/2/4/8 bytes, Mac Roman text column option.

Done (`state/byte_tools.rs`, new, pure, 4 tests; wired in `views/bytes.rs`):
- Inspector now reads up to 16 bytes: f32/f64 BE+LE, FILETIME, FAT date, Unix seconds (4 bytes), GUID (16), UTF-8, UTF-16 BE/LE, Mac OS Roman.
- Go to byte: `+N` / `-N` relative to the caret, `N%` of the length, plus the old decimal/hex. Dead `go_to_target` and `has_value` removed.
- "Copy as" buttons in the side column: Hex, Spaced, C array, Base64 (in-house), Text. Ctrl+C is still spaced hex. Capped at 1 MiB as before.
- fmt, clippy `-D warnings`, `cargo test --workspace` (793 + 1124) pass.

Left (spec 4.6, not started):
- **No screenshot** (dark or light) of the side column and the Go to field.
- **Find** bytes/text with next/previous and match count (background, cancellable).
- Bytes per row 8/16/32/auto and grouping 1/2/4/8 (`BYTES_PER_ROW` is a const used by `ByteWindow` and the row writers).
- Minimap strip coloured by byte class; highlight of equal bytes under the cursor.
- Copy-as buttons have no key path yet (needs bound actions in `keymap.rs`, an E-owned file: append at the end of the `bytes` block).
- Buttons do not fade; hover is a colour change only.

Asks for other lanes: none.

## Q5 second half (2026-11-17): Find, row layout, minimap, equal bytes, Copy-as keys. DONE, seen running in dark and light.

Done:
- `state/byte_view.rs` (new, pure, 4 tests): `PerRow` (Auto/8/16/32) and `per_row()` for Auto, Find pattern parsing (text or hex, 64 bytes), chunked `find_first` / `find_last` / `find_next` (wraps both ways) / `count` (cap 10,000) over a reader closure, all cancellable and bounded, minimap classes (`classify`, 160 strips of 64 sampled bytes).
- `state/bytes.rs`: `BYTES_PER_ROW` is now the default only; `ByteWindow` carries its row width, `Selection::moved` takes it, hex rows take bytes per row and group (1/2/4/8; a group boundary is one space, every eighth byte one more), `row_marks` takes the row bytes and marks bytes equal to the cursor byte (`Mark::Same`, `hover` tone, below Selected and Field). Tests updated and extended to every layout.
- `views/bytes.rs`: an options bar (Per row, Group segmented controls, Find), a Find bar (Ctrl+F; Text/Hex, Previous/Next, match count "420 matches" or "10,000+", "No match", errors in words; whole match selected; background, cancelled on edit, close or file change), a minimap strip beside the grid (click and drag scrolls; the viewport is marked in `pin`), the grid re-anchors on the same top byte when the row width changes, Auto drops the side column only when 8 per row does not fit with it.
- Keys (`keymap.rs`, appended in the `bytes` block, new `BytesFind` context): Ctrl+F Find, F3 / Shift+F3 and Enter / Shift+Enter next and previous, Esc closes, Alt+H toggles Text/Hex, Ctrl+V pastes into the field; Ctrl+Shift+C hex, Ctrl+Alt+C C array, Ctrl+Shift+B Base64, Ctrl+Shift+T text (Ctrl+C stays spaced hex).
- `theme/mod.rs` (lane E file, appended): `BYTES_MINIMAP_WIDTH`.
- fmt, clippy `-D warnings`, `cargo test --workspace` (804 + 11) pass. Seen in the running Quick Look on a 140 KB test file: dark and light (Find with 420 matches, equal-byte marks, minimap with the viewport mark, 32 per row with groups of 4).

Left / limits:
- Find is case-sensitive (no "ignore case" toggle); the match count scans the whole stream up to 10,000 hits and is not progressive on a huge disk (it reads every byte until it finishes or the field changes).
- Minimap samples 64 bytes per strip, so a narrow feature between strips is missed; it is per stream, not live.
- Per-row and group choices live in the view (reset with Quick Look); a persisted setting is E's Settings table: ask lane E for `bytes.per_row` and `bytes.group` keys (optional).
- Motion: the Find bar and the minimap fade in (`QUICK`); chip selection and hover are instant colour changes (no cross-fade). Not checked with reduced motion on.
- The `shot.ps1 type` command does not reach the Find field (VK_PACKET carries no key char); `key shift+<letter>` does. Run it with Windows PowerShell, not pwsh.
- The `lane-q` worktree is stale (stops at Q2); Q3 to Q5 were built on `dev` in the main tree.

Asks for other lanes: lane E, optional settings keys above.

## Q6 (2026-11-17): Search tags, engine. DONE (tests only: nothing to see yet). fmt, clippy `-D warnings`, `cargo test --workspace` (1950) pass.

What the engine already covered (m4-search): kinds, size range, modified range, scope (Location), hidden. Not re-done.

Done:
- `Query.extensions: Vec<String>` (lib `search/query.rs`): folded, leading dot ignored, OR within the list, `""` = names with no extension; a leading-dot name (`.txt`) and `name.` have none. Part of `has_filters` and `same_filters` (compared as a sorted folded set, so order and case do not break narrowing). 1 test (case, accents, tar.gz, no-extension, narrowing equals fresh).
- `search/meta.rs` (new, in lib): `FileMeta` (created, taken, camera, lens, ISO, focal x100, width, height, has GPS), `MetaKey` (path hash + size + modified), `MetaCache` (get valid only while size and modified match; `insert` cuts texts to 255 bytes, caps at 2 M records), `save`/`load` of `<cache>/meta/<name>` (format in the module docs; bounded reader: count checked against file length before allocating, hashes strictly ascending, reserved bits, UTF-8, no trailing bytes; `Ok(None)` for another magic/version), `MetaQuery` (ranges and texts OR within a kind, AND across kinds; `needs_picture`), `MetaSource` trait (`path`, `read`), `MetaProgress` (total/done atomics) and `refine(index, entries, query, cache, source, cancel, progress)` (parallel, reads only cache misses, picture tags look at image-kind files only, Created-only looks at every entry, cancel returns `None` but keeps what was read). 4 tests (round trip + validity, every truncation and hostile edits, OR/AND, read-once/changed-mtime/cancel).
- `state/picture_meta.rs` (app): `from_exif(&Metadata) -> FileMeta` (Make+Model without doubling, Lens, ISO, Focal length, Taken, size, GPS) and `parse_taken` ("Taken" read as UTC). 2 tests. `#![allow(dead_code)]` until Q7 uses it.
- `make_query` in `state/search.rs` sets `extensions: Vec::new()`.

Decision (recorded because Q7 depends on it): **Created is not in the name index.** The index has no creation column and adding one means a persist format bump and 8 bytes per entry (40 MB at 5 M). Created goes through the metadata cache like the picture tags (read on first use for the entries a query already left). So a "Created" chip is refine-time, not scan-time; it is slower than Modified on a big result set and shows progress.

Left for Q7 (needs the UI, not built):
- A `MetaSource` for host volumes: `path` = volume id + path (use `Index::folder_path` + name), `read` = stat for `created` plus the first 1 MiB through `preview::exif::parse` -> `picture_meta::from_exif`; `Some(FileMeta::default())` for a readable non-picture. Files inside disks and images have no host path: leave those tags to say "Not available inside disks" or read through the provider.
- Where `refine` runs: after `Index::search` returns, on the background executor, on `Hits::entries_in_order()` (or `by_entry`), result becomes the listing's order. Load the cache once (`MetaCache::load`) and save after a refine that read something (tmp + rename like the search index). Progress in the field comes from `MetaProgress`.
- `Filters` (app) needs `extensions` and a `MetaQuery`; narrowing for refine is "same MetaQuery, text only longer" (the cache makes a repeat cheap anyway).
- Typed forms parser (`kind:picture modified:2025 camera:"X-T5"`), chips, suggestions, `label:` (waits for E9's `Labels`).
- Dimensions tag: engine takes width and height range lists separately; Q7 decides the chip wording.

Asks for other lanes: none.

## Q7 (2026-11-17): Search tags, UI. DONE, seen running in dark and light (suggestions, chips, Created/Camera refine with live progress).

Done:
- lib `Hits::retain(keep)` (+1 test): hits narrowed to an ascending entry list, order kept.
- `state/search_tags.rs` (new, pure, 3 tests): `Chip{label, Spec}`, typed forms (`kind: ext: size: modified: created: taken: camera: lens: iso: focal: dim: gps: where:`, quoted values, `>`/`<`/`A-B`/`A..B`, years, `YYYY-MM[-DD]`, today/week/month/year/lastyear), `take_typed` (finished words only; bad values stay text), `suggest` (typed form, catalogue by word prefix, free text as extension/year/camera/lens) and `highlight` (bold runs).
- `Filters.chips` + `add_chip` / `remove_chip` / `extensions()` / `meta_query()` (+1 test). Kind, Size, Modified, Location chips also set the old fields, so the filter row (toolbar) stays in sync (seen: Kind chip lights the Kind button). A second Size/Modified/Location chip replaces the first; other groups are OR.
- `state/search.rs`: after the scan, Created and picture tags run `refine` on the background executor (host sources only; `HostMeta` = stat for created + first 1 MiB through `exif::parse` for pictures; cloud placeholders are not read, so nothing downloads). The cache loads once, saves to `<cache>/meta/files.meta` (tmp + rename) after a read that added to it. `LastSearch` keeps the unrefined hits (narrowing stays correct); the listing gets the refined ones. `meta_progress()` and `notice()` feed the field ("Reading details… 47,934 / 383,589"; "Not available inside disks").
- `components/search_field.rs`: chips before the text (fade in, close button, Backspace at the start removes the last; the field grows with its first two chips), suggestion list under the field (deferred popover, fade in, bold matched word starts), typed forms become chips as you type the space after them. Keys (appended in `keymap.rs`, context `SearchField && Suggesting`): Down/Up highlight, Tab accepts the highlighted or first, Enter accepts the highlighted (else goes to the list as before), Esc closes the list.
- fmt, clippy `-D warnings` pass; tests: see the hand-off.

Left / limits:
- **`label:` tag not done**: lane E's `Labels` (E9) is not merged. Ask for lane E: `Labels::matches(path, colour)`; Q then adds `Spec::Label`, a suggestion row per colour and the `label:` typed form.
- Chip removal has no animation (adding fades in).
- Inside disks and images the Created and picture tags are not available (the field says so; results are empty). A provider-based `MetaSource` would fix it.
- First picture-tag search over a big tree is slow (about 6,000 pictures a second here: 383,000 pictures took over a minute); later ones come from the cache. The tail of the read stalled near the end on this machine's home folder (a few slow files); not chased.
- Dimensions chips mean "at least this size". Two Dimensions chips combine widths and heights separately.
- `shot.ps1 type` still does not reach the field; the shots used `key` per letter.
- While testing I switched the app theme to Light in the real settings file and set it back to `system`.

Asks for other lanes: lane E, `Labels::matches` (see above).

## Q8 (2026-11-18): 3D preview, STL / OBJ / PLY. DONE. Seen running (shaded and wireframe, dark); orbit drag tested in unit tests only.

Done:
- lib `model/` (`mod.rs`, `stl.rs`, `obj.rs`, `ply.rs`): `Mesh` (welded vertices, indices, bounds, watertight check), `Builder` with caps, cancel flag checked every 4096 items; binary and ASCII STL (triangle count checked against the body length), OBJ (v/f with negative indices, polygons fanned), PLY (ascii and binary little/big endian, list properties capped at 1024, face indices checked). Fuzz target `fuzz/fuzz_targets/model.rs`. 7 lib tests.
- app `viewport/` (wgpu 30 off-screen render, read back into the GPUI view: the design's fallback presenter, not the §7.2 child window, because Q2 found DirectComposition conflicts), `camera.rs` (orbit, wheel zoom, pan, clamped; 3 tests), `views/model_view.rs` (input, background frames), wired into the Quick Look Preview tab (`preview/model.rs`, `views/preview.rs`): Shaded / Wireframe / Reset view, facts line ("25,600 triangles · 12,800 vertices · 54.00 × 54.00 × 14.00 mm · Watertight · Millimetres assumed"), setting `ql_model_view` for the default mode.
- Camera distance 2.4 -> 3.0 so the box's bounding sphere fits the frame (the unit test caught corners clipping).
- fmt, clippy `-D warnings` clean; `cargo test --workspace` all pass.

Left / limits:
- Orbit/zoom/pan by mouse not exercised by eye (the shot tool cannot drag). Reset view and Wireframe were.
- The side Preview pane still shows the type icon for models; only Quick Look renders them.
- No fuzz run yet (Linux/macOS only); target compiles.
- New deps: wgpu 30.0.2 (MIT/Apache-2.0) plus what Cargo.lock shows; commented in Cargo.toml.

Asks for other lanes: none.

## Q9 (2026-11-18): 3D glTF/GLB and 3MF, Q motion pass. DONE. Seen running in dark (GLB cube, deflated 3MF cube with "Millimetres assumed"). fmt, clippy `-D warnings`, `cargo test --workspace` pass (865 + 1162).

Done:
- lib `model/gltf.rs`: GLB container (chunk bounds checked) and glTF JSON through `serde_json`; buffers from the BIN chunk or `data:` base64 URIs only (a separate file or URL is refused with a sentence); scene nodes with matrix or TRS, depth 32, 100 000 visits; triangle, strip and fan primitives; positions float VEC3, indices u8/u16/u32; every accessor range checked against its buffer, strides checked, sparse refused; mirrored transforms flip winding.
- lib `model/threemf.rs`: in-house zip reader (stored and deflate through `miniz_oxide` with an output cap, no zip64, central directory bounded) and `quick-xml` over `3D/3dmodel.model`: objects, components (depth 8, 20 000 instances), build items, transforms, unit scaled to millimetres. `model/xform.rs`: shared 4x4.
- `ModelFormat::{Gltf, ThreeMf}`; `millimetres()` true for STL and 3MF (glTF is metres, no note). The app needed no change: the provider and Quick Look pick them up by extension.
- Dependency: `serde_json` 1 (MIT OR Apache-2.0, already in the lock), commented in Cargo.toml.
- Fuzz target `model` now runs all five formats (compiles; not run, Windows). 5 new tests (GLB nodes and transforms, data URI vs separate file, 3MF units and components, hostile truncation and bit flips for both, extension lookup).
- Motion pass: search chip removal now fades and narrows out (a ghost for the QUICK beat, reduced-motion form through `timing_for`).

Left / limits:
- **Hover and pressed fills are instant colour changes on every Q surface** (and across the app: GPUI `.hover` has no cross-fade). Spec §9 asks for a colour cross-fade; this needs one shared helper (per-element animated hover state) and belongs to the app-wide polish, not a Q unit. Same for the Rendered/Source and Preview/Bytes switches (instant swap, no slide) and the Properties Image-details expand motion.
- Not seen: chip removal animation (needs a pointer click on a chip in a running search); light-theme shots of the 3D toolbar (unchanged from Q8).
- glTF: no textures or vertex colours, no sparse accessors, no external `.bin`/image files (the volume `FileSystem` sibling read from the design is not wired: the provider only hands the parser the file's bytes). 3MF: no colours, slices or beam lattice; first `.model` part only. No fuzz seeds for glTF/3MF yet (`fuzz_seeds` is for HFS+); no fuzz run.
- Side Preview pane still shows the type icon for models (Q8 note).
- Q lane is complete (Q1 to Q9). Still open asks: lane E `Labels::matches` for `label:`, optional settings keys (`bytes.per_row`, `bytes.group`, markdown view), HTML keyboard focus, shell thumbnail provider check now that W3 is merged.

Asks for other lanes: none new.
