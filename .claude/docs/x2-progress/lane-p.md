# Lane P progress (X2 preview and search)

Branch `lane-p-preview`, worktree `.worktrees/lane-p`.

## P1 done (2026-11-18)
- `preview/highlight.rs`: syntect (parsing + pure-Rust regex) with two-face syntaxes; scopes map to 8 `Token`s; caps 5 MB file / 10,000-byte line; cancel checked per line; 5 tests incl. hostile input.
- `TextPreview::with_highlights` keeps row-relative spans (counted in the cache cost, dropped with the preview). `TextProvider::load` highlights on the background executor.
- `Colors::syntax` (8 tokens, day and night, contrast >= 4.5 on sheet and well, tested). L1 carries them into the theme `[syntax]` table.
- Quick Look text rows and the pane's peek well draw coloured runs (`components::details::code_line`).
- Quick Look: one cluster (pin, full screen, close) from `AuxFrame` (`AuxOptions::full_screen`); the panel header's own maximize and close are gone (keyboard: F11, Esc, Ctrl+W unchanged). Removed the `the_close_button_closes` test with the button.
- Checks: fmt, clippy -D warnings, `cargo test --workspace` pass; dark screenshot of Quick Look checked. Light not screenshotted (P1 is not a checkpoint).

## Left / notes
- Deviation: whole text (<= 256 KB, `MAX_TEXT_BYTES`) is highlighted in one go on load, not first-screen-then-chunks; the 5 MB cap never binds today. Revisit if a time budget is missed.
- Asks for lane L: move `Colors::syntax` into theme files (L1); Quick Look cluster uses `window_control` as is.
- No `unsafe`, no asks for lane S.
- dev fast-forward: not done (P1 is not a checkpoint).

## Hand-check for Julian
- Open a .rs, .toml, .ts, Dockerfile and a shell script without extension in Quick Look and the pane: colours sensible in light and dark.
- Quick Look title bar shows only pin, full screen, close; no native maximize/close pair anywhere.

## P2 done (2026-11-18)
- Rebased on `dev` (L1): P1's `Colors::syntax` removed; code colours come from `Theme::syntax` (`Syntax::colour(Token)`), two new tokens `Tag`, `Attribute`.
- `image` features + tga, dds, hdr, exr, qoi, pnm. `preview/pictures.rs` (`PictureProvider`, asked before `ImageProvider`, returns `Content::Pixels`): ICO, TGA, DDS, HDR, EXR, QOI, PNM, animated WebP (all frames), SVG (resvg via `thumbnails::rasterize_svg`, 2048 edge), icns (existing reader), camera RAW. Header size and caps checked before decode, `catch_unwind`, long side scaled to 4096.
- `preview/raw.rs`: largest embedded JPEG via TIFF directories (CR2 NEF ARW DNG ORF RW2 PEF SRW), Fuji header (RAF), CR3 `PRVW` box; orientation applied; bounded walks; 5 tests incl. junk.
- Quick Look image has an element id, so GPUI steps animated GIF/WebP frames.
- Checks: fmt, clippy -D warnings (app), `cargo test -p disk-atlas preview::` pass. Not screenshotted (no checkpoint).

## P2 left / asks
- **WIC/shell fallback for HEIC, AVIF, JXL not built**: waits for S2's `shell::decode_image` (not on `dev`); the shell thumbnail needs a host path and `Subject` has none. Add a `Kind::Shell` in `pictures.rs` once S2 lands.
- Zoom re-decode at 1:1 (spec 4.2 last bullet) not built; images are scaled to 4096 at decode. Existing PNG/JPEG/GIF/BMP/TIFF/WebP-still path still uses GPUI's decoder (no downscale).
- The pane's peek still shows animated pictures as a still (only Quick Look has the element id).
- Hand-check: open .svg, .ico, .tga, .qoi, .webp (animated), .gif, a .CR2/.NEF/.ARW/.DNG and .CR3 photo in Quick Look.

## P3 part 1 done (2026-11-18); P3 is NOT finished
Built (commit "P3 (part 1)"):
- `crates/app/src/media/`: `ffmpeg.rs` (locate: `DISK_ATLAS_FFMPEG_DIR`, exe dir, PATH; `run_capped` with output cap, timeout, cancel; `poster`; probe), `probe.rs` (defensive ffprobe JSON parser, 3 tests), `job.rs` (kill-on-close job object through `win32job`, so no `unsafe` and **no ask for lane S**), `extract.rs` (extraction cache: 2 GiB per file, 4 GiB total, oldest out, cleared at start, names made here, 2 tests).
- `preview/media.rs`: `MediaProvider`, `MediaPreview { kind, path, probe, poster, sidecar }`, `facts()` (Title, Artist, Album, Duration, Video, Audio, Bit rate) = the provider function for Properties' Media section. `Preview::Media`, `Content::Media`, `Preview::picture()` (cache release covers posters). `Subject.host_path` added (filled from the listing for host files, else the file is staged).
- Quick Look tab: poster over facts, or "Install ffmpeg to play videos/audio." with a path hint. Pane peek shows the poster.
- Deps (Cargo.toml comments): `cpal` 0.18 (Apache-2.0, 2026-08-16), `win32job` 2 (MIT/Apache, 2026-11-10), `serde_json` into the app crate.
- Checks: `cargo check`, clippy -D warnings (app), `cargo test -p disk-atlas media::` 11 pass (incl. a real ffmpeg clip: probe, poster, runaway child cut off). No screenshot yet; workspace tests and light/dark shots belong to the checkpoint.
- The ffmpeg on this PATH is a 2013 build: `scale=-2` is refused there, so posters use `h='trunc(ow/a/2)*2'`.

## P3 part 2 done (2026-11-18); P3 checkpoint passed
- `media/player.rs`: engine, no UI types. ffmpeg children (video: `fps=<=60,scale<=1920 wide` to raw BGRA on a pipe; audio: f32le at the device's rate and channels), `cpal` output on its own thread, one clock (audio samples taken by the device; a wall clock when there is no sound), frame queue of 3, ring of 1.5 s, seek = new generation + kill both children + start two new, children go through `ffmpeg::command` and `job::adopt`, killed on drop. Sound values from the file are clamped (no NaN). Volume and mute are process statics so the next file starts as set.
- `views/media_view.rs`: the Quick Look player. Timer task polls the engine (8 ms while a video plays), turns the due frame into a `RenderImage` (old texture dropped), controls bar: play/pause, elapsed, scrub (hover time, seek on release), total, loop, mute, volume. Fades out after 2 s over a playing video, back on pointer movement; instant under reduced motion; audio keeps the bar up. Click the picture, K = play/pause, Left/Right = 5 s (the panel forwards them when a player is on screen, else they scroll), M = mute. Opens paused on the first frame (not autoplay: arrowing through files must not blast sound). Audio with no cover shows the kind icon.
- No sidecar: the poster is the shell's thumbnail of a host file, over the "Install ffmpeg" notice (task 4 done).
- Video thumbnails inside disks: `state/thumbnails.rs` `video_eligible` + `video_poster` (probe, poster at 10% on a staged copy, copy removed; files over 128 MiB are skipped, four at a time so at most 512 MiB staged). Host files keep the shell thumbnail first; ffmpeg is the fallback.
- Fixed a part-1 race in `ffmpeg::run_capped`: a child that closed its pipe a moment before exiting was killed and reported as "ffmpeg failed" (random probe and poster failures). It now waits for the exit within the timeout; test probes 20 times.
- Measured (release, 1280x720 mpeg4, this machine): 29.8 to 30.3 frames shown per second, 1 to 2 us per frame to build the image on the UI thread (the `Vec` is moved, not copied; the texture upload happens at paint and is not in that figure). 1080p was not measured. Logged every 2 s at debug as "media: frames shown".
- Icons `media_play/pause/volume/mute/repeat` in `assets/icons/`, embedded in `assets.rs` (not themeable yet). Tokens: `metrics::MEDIA_*`, `motion::MEDIA_CONTROLS_*`.
- Checks: fmt, clippy -D warnings, `cargo test --workspace` pass. Dark and light screenshots of Quick Look on a video (playing, paused with controls, scrub hover tooltip), an audio file with cover, and ffmpeg missing (with poster).

- dev fast-forward: done (rebased on dev at L3, clippy and app tests re-run after the rebase).

## P3 left / asks
- **Properties Media section: ask for lane L.** `MediaPreview::facts()` is the provider function; call it through L5's `MetaProvider` when L5 lands on `dev`. Not wired.
- **Job object `unsafe`: none**, `win32job` does the calls. Ask for lane S: nothing to review.
- Not built or not verified: video thumbnails inside a real disk (no HFS+ image with a video at hand; the code path is the same `stage` + `poster` the Quick Look tests cover); 1080p/4K frame cost; rotation metadata (a phone video with a rotate tag is scaled to the unrotated size, so it may look squashed); media buttons are mouse-only (the keys K, M, Left, Right cover them; they are not Tab stops).
- The ffmpeg here is a 2013 build: no x264, so test media is mpeg4 in AVI. A Python `ffmpeg.exe` shim is on PATH; it spawns a second process, so `kill` of the shim leaves the real ffmpeg to die when its pipe closes (the job object ends it at exit). Real ffmpeg builds are direct.

## Hand-check for Julian (P3)
- Install ffmpeg or put `ffmpeg`/`ffprobe` beside the exe; open an .mp4, .mkv, .mp3 with cover art in Quick Look: poster, facts. With ffmpeg absent: the "Install ffmpeg" notice.
- Play a real .mp4 / .mkv (H.264) in Quick Look: sound and picture together, scrub by dragging, Left/Right, K, M, loop, volume. Click the picture to pause. A 1080p or 4K clip: smooth?
- Arrow to the next file while playing: the old one stops at once (check Task Manager for stray ffmpeg).
- A video and an audio file inside a mounted HFS+ image: Quick Look plays them; icon view shows video posters.

## P4 part 1 done (2026-11-18); P4 is NOT finished
Built (commits "P4 (part 1)" and "P4 (part 2 engine)"):
- Deps (Cargo.toml comments): `csv` 1.4.0 (MIT/Unlicense, 2025-10-17), `pdfium-render` 0.9.5 (MIT/Apache, 2026-11-01; features `pdfium_latest` + `thread_safe`, no `image`). pdfium itself is bound at run time (`DISK_ATLAS_PDFIUM_DIR`, exe dir, system).
- CSV/TSV: `preview/table.rs` (`TableProvider` by extension csv/tsv/tab/psv, `TablePreview` = one string arena + offset tables, `TableBuilder` for P5 to reuse; caps 32 MiB read, 1M rows, 256 columns, 512 B/cell, 16M cells; delimiter sniffed from the first 64 KB, UTF-8/UTF-16 BOM/fallback through `text::decode`), `views/table_view.rs` (virtual grid, sticky header that follows the horizontal scroll, row numbers, footer with counts, delimiter and encoding, "Showing the first N rows" note). 6 tests incl. hostile input.
- PDF engine: `preview/pdf.rs` (`PdfProvider`, `PdfSession` open/render/find, `PdfPreview::facts()` = the provider function for Properties' PDF section, caps: 128 MiB file, 20k pages, bitmap 8192 px edge / 40 MP, page sizes clamped, panics caught). Quick Look shows page 1 with a facts line; the pane peek shows page 1. Missing library: "Install pdfium" notice; encrypted: a notice (no password prompt yet).
- Checks: fmt, `cargo clippy -p disk-atlas --all-targets -D warnings`, `cargo test -p disk-atlas table` and `preview::pdf` pass.

## P4 left (do these next, "P4 part 2")
- **The PDF tests that need pdfium did not run**: auto mode refused to load the downloaded `pdfium.dll` (I fetched bblanchon/pdfium-binaries' `pdfium-win-x64.tgz` into the session scratch folder). `a_real_page_renders_and_is_searched` and the hostile-file test pass trivially without the DLL. Julian: put `pdfium.dll` next to the exe (or set `DISK_ATLAS_PDFIUM_DIR`) and run `cargo test -p disk-atlas preview::pdf`, or allow the run in the next session.
- **Scrolling viewer** (`views/pdf_view.rs`): `gpui::list` with variable page heights from `PdfPreview::pages`, pages rendered on demand through `PdfSession::render` on the background executor, a small LRU of page pictures (drop textures with `cx.drop_image`), fit width / fit page / zoom, "page n of m", Find over `PdfSession::find` with highlight rectangles drawn over the page, password prompt for `PdfStatus::Locked` (`PdfSession::open(bytes, Some(pw))`).
- Properties PDF section: ask for lane L: call `PdfPreview::facts()` through L5's `MetaProvider` when L5 is on `dev` (same as P3's `MediaPreview::facts()`).
- No screenshot of the CSV grid or the PDF page yet. Dark and light shots of both belong to P4's finish.
- No fuzz target (the CSV parser is the `csv` crate; the PDF parser is pdfium): nothing in `crates/lib`.
- Ask for lane S: none (no `unsafe`).

## Hand-check for Julian (P4)
- Open a .csv, a .tsv and a semicolon file with Windows-1252 text in Quick Look: header row stays while you scroll down and sideways; footer shows the delimiter and encoding. A huge CSV (hundreds of MB): opens quickly with the "first N rows" note.
- With `pdfium.dll` beside the exe: open a PDF in Quick Look and the pane: page 1 and a facts line. Without it: the "Install pdfium" notice.

## P4 part 2 done (2026-11-18); P4 is finished
- `views/pdf_view.rs`: the scrolling viewer. `gpui::list` with page heights from the page sizes and zoom (scroll bar right before any page is drawn); pages rendered on demand on the background executor at the shown size x scale factor, cache of 192 MiB (farthest from the top out first, textures dropped with `cx.drop_image`), 120 ms fade-in for a fresh picture (none under reduced motion). Fit width / fit page / zoom 25-500 % (buttons, Ctrl+= / Ctrl+- / Ctrl+0), the place in the page is kept across zoom and resize, horizontal pan when zoomed past the width, "Page n of m" follows the scroll (list scroll handler), PageUp/PageDown scroll it. Facts line (title, author, pages, page size) as footer. Opens its own session from `PdfPreview::bytes`.
- Find (Ctrl+F or the button): searches every page in batches of 8 on the background executor after a 200 ms typing pause, up to 5000 matches, highlight rectangles over the pages (current match stronger), "k of n" with a "..." while searching, Enter / Shift+Enter / Next / Previous, Esc closes. Typed text, backspace and paste are handled by the viewer (no IME, no caret movement).
- Password prompt for `PdfStatus::Locked`: masked box, Enter or Open, "That password is not right." on a wrong try, opens at once when right. Focus goes to the box once; Esc gives it back to the panel.
- Keymap: `quick_look::PdfFind/PdfZoomIn/PdfZoomOut/PdfFitWidth` in the panel context; `pdf::{Confirm, Previous, Close, Ignore}` in the new `PdfInput` context (same trick as the bytes fields: panel keys bound to nothing inside the box). `PdfPreview::facts_of` is shared by the footer and the future Properties section.
- Real pdfium: `pdfium.dll` (bblanchon x64, fetched to scratch) loaded with `DISK_ATLAS_PDFIUM_DIR`; `cargo test -p disk-atlas` 963 pass with it, including `a_real_page_renders_and_is_searched`. fmt, clippy -D warnings pass.
- Screenshots in `shots/p4/` (dark and light): PDF with Find highlights, PDF zoomed out and scrolled, CSV grid, password box. The light ones ran with an isolated `APPDATA` (theme = light), Julian's settings file untouched. Also seen working: wrong then right password on an AES-256 file, page counter, zoom keeping the place.

## P4 left / asks
- Properties PDF section: ask for lane L (`PdfPreview::facts()` through L5's `MetaProvider`), as before.
- Not built: Find does not scroll horizontally to a hit when zoomed past the width; media/PDF buttons are mouse-only (shortcuts cover them, they are not Tab stops); text selection and copy from a PDF; links; no Up/Down scrolling inside a PDF (Up/Down still change file; wheel and PageUp/PageDown scroll). A 20k-page file's Find walks every page (stops when the text changes or Find closes).
- Highlights follow pdfium's text bounds; a few pixels off at some sizes on the pymupdf test file.
- Ask for lane S: none (no `unsafe`).

## Hand-check for Julian (P4 part 2)
- Put `pdfium.dll` next to the exe. Open a long PDF in Quick Look: scroll, zoom buttons and Ctrl+= / Ctrl+- / Ctrl+0, Width and Page, Find (Ctrl+F, Enter, Shift+Enter, Esc). A big scanned PDF: pages appear within a moment and memory stays bounded.
- A password-protected PDF: the box, a wrong password, the right one. Esc from the box, then Up/Down change file.

## P5 part 1 done (2026-11-18); P5 is NOT finished (handler host and checkpoint left)
Built (commit "P5 (part 1)"):
- `preview/office/`: `package.rs` (zip with caps: 10,000 entries, 20 MB per XML part, 8 MB per picture, 160 MB total, inflate ratio 200 to 1, panics caught; XML walker with local names, entities resolved, depth cap 256; relationships), `word.rs` (docx: headings by style, bold/italic/underline/strike, bullet vs numbered from numbering.xml, tables, inline pictures; odt: same through content.xml with span styles), `slides.rs` (pptx: one `Block::Card` per slide, title, text, pictures, presentation order), `sheet.rs` (xlsx: shared strings, styles to number/percent/date/time formats, gaps; ods: repeat caps, trailing blank rows dropped), `mod.rs` (`OfficeProvider`, `OfficePreview { body, kind, host_path }`, `Body::{Document, Sheets, Legacy}`, the `Sink` block builder, picture caps: 24 pictures, 12 MP each, 96 MB decoded). Legacy doc/xls/ppt (OLE signature) give `Body::Legacy`: a notice only so far.
- Markdown model gained `Flags::underline`, `Block::Image(idx)`, `Block::Card`; `components::markdown::render_with_images`. `TableView` footer says "N rows, M columns" for sheets (delimiter 0).
- `views/office_view.rs` (document column, sheet tabs over the P4 grid, legacy notice); `Preview::Office`, `Content::Office`, `Preview::pictures()` (the cache releases every picture of an Office preview). `quick-xml` added to the app crate (already in the workspace).
- 10 tests: junk, a deep-nesting bomb, a package with no main part, entities, docx/odt/pptx/xlsx/ods fixtures, number and date formats, repeated ODS rows. fmt, clippy -D warnings, `cargo test -p disk-atlas preview::` (155) pass.
- **No screenshot**: the shot tool's clicks and keys had no effect on the running window this session (screen locked or input blocked), so the Office views were never seen. Fixtures to open: `scratchpad/office/{report.docx,sales.xlsx,deck.pptx}` are gone with the session; rebuild small ones (the tests show the XML).

## P5 left (do these next, "P5 part 2")
- **Handler host (Windows, `unsafe`)**: `opus-engineer` builds it, lane S reviews the `unsafe` BEFORE the checkpoint fast-forward (ask in `lane-s.md`: not written yet, the code does not exist). Spec 4.5: `HKCR\.<ext>\ShellEx\{8895b1c6-b41f-4c1c-a562-0d564250836f}` to CLSID, create out of process, `IInitializeWithFile` then `IInitializeWithStream`, `SetWindow` on a child HWND inside the Quick Look body (same placement as `components/html_pane.rs`), `DoPreview`, `SetRect` on resize, `Unload` on close or file change, 5 s hang timeout then the built-in view shows. `OfficePreview::host_path` is already carried for it; `OfficeView` should try the handler first for host files and fall back to `body`. Legacy files: handler, else the notice.
- ODF presentations (odp) are not read (spec lists odt and ods only). `Body::Legacy` shows "No preview for this format" with no shell thumbnail yet.
- Properties Document section (P4 PDF and P5): register a `MetaProvider` with id `document` in `state/meta.rs` (`register_builtin`); L5 left the key reserved. Not done for PDF or Office yet. Office facts could come from `docProps/core.xml` and `app.xml` (title, author, pages, words).
- Checkpoint (◆): fmt, clippy, `cargo test --workspace`, light and dark screenshots (Office document, workbook with tabs, slides, PDF/CSV from P4), rebase on `dev`, `merge --ff-only`. Not done (not run for P5 yet).
- Known simplifications: lists are flat (no nesting), table cell pictures dropped, docx styles beyond Heading1-9/Title/Subtitle are not followed, docx hyperlinks are plain text, xlsx formulas show their cached value, date formats show ISO dates.

## Hand-check for Julian (P5 part 1)
- Open a .docx, .xlsx (with two sheets), .pptx and .odt/.ods in Quick Look, from a normal folder and from inside a disk image: headings, bold/italic, lists, tables, pictures; sheet tabs; one card per slide; dates and percentages read right in the workbook.
- Open an old .doc/.xls/.ppt: "No preview for this format." Open a corrupt or password-protected Office file: a message, no crash.

## P5 part 2 done (2026-11-18); P5 checkpoint gates pass, **dev fast-forward pending lane S's `unsafe` review**
Built (commit "P5 (part 2)"):
- `platform/preview_handler.rs` (`opus-engineer`, reviewed by me for flow; `unsafe` review is an ask in `lane-s.md`): `has_handler(path)` (`AssocQueryStringW` shell-extension lookup, follows ProgIDs), `Host::start(window, area, path, visuals)`, `status()`, `set_bounds`, `set_visible`, drop = unload. Out of process only, own STA thread with a message loop, hang gate (a worker abandoned inside a COM call is counted; 3 stuck = no more handlers this run).
- `components/handler_pane.rs` + `OfficeView`: for a host file with a registered handler the built-in view is drawn at once and the handler's popup covers it once `DoPreview` returned; handler missing, failed, in-process only, or no answer in 5 s (`GIVE_UP`) = built-in view stays. Theme well/ink colours are offered through `IPreviewHandlerVisuals` (Word ignores them and follows the Office theme). The popup hides with the Preview tab (`PreviewPanel::shows_office`) and goes with the file (view dropped = `Host` dropped). `html_pane::{Area, imp helpers}` made `pub(crate)` and shared.
- Deviation from spec: popup, not child HWND (GPUI/DirectComposition; see spec "Changes during build"). Env `DISK_ATLAS_NO_PREVIEW_HANDLER=1` forces the built-in renderer.
- Properties **Document section** done: `state/meta.rs` `DocumentMeta` (id `document`): PDF (pdfium facts) and Office/ODF (`preview/office/props.rs`: core.xml, app.xml, meta.xml; title, author, pages, words, dates, application; caps as the package reader). 3 tests. L5's `MetaProvider` was on `dev`, so no ask for lane L remains for P3/P4/P5 except the P3/P4 providers noted below as already registered (`media`, `document`).
- Checks: fmt, `cargo clippy --workspace --all-targets --all-features -D warnings`, `cargo test --workspace` (996 + 1162 pass, 0 failed). Live on this machine (Office click-to-run, Word and Excel handlers are LocalServer32): handler shows for .docx and .xlsx, follows the window, 1 popup while open and 0 after Esc, rapid Up/Down no crash, a broken .docx falls back to the notice. Screenshots in `shots/p5/` (screen grabs, dark and light): built-in docx and xlsx, handler docx and xlsx, broken file. Built-in pptx and ods/odt were not screenshotted (only tests).

## P5 left / asks
- **Ask lane S**: review `platform/preview_handler.rs` (see `lane-s.md`), then fast-forward `dev` from `lane-p-preview` (rebase first; `git -C <main checkout> merge --ff-only lane-p-preview`) or tell lane P to.
- Not built: keyboard focus into the handler (`TranslateAccelerator`; clicking the handler gives it focus, so Esc/arrows then go to Word until you click the panel header); the handler's popup covers GPUI popovers and tooltips over the body (same as the HTML page); the pane's peek does not use handlers (Quick Look only); a handler that really hangs was not reproduced (the 5 s path is by construction); in-process-only handlers are refused (built-in view); odp is not read; legacy doc/xls/ppt show the handler if there is one, else "No preview for this format" (no shell thumbnail yet).
- Light-theme handler: Word stays black if the user's Office theme is black. Excel and others follow the colours given.

## P5 `unsafe` review of `platform/preview_handler.rs` (2026-11-19, lead session, line by line): **accepted with two fixes**
Accepted as written:
- `handler_clsid`: `AssocQueryStringW` with NUL-terminated inputs (checked / `w!`), 64-unit buffer (a CLSID is 39), `length` only lowered, any non-zero HRESULT (incl. `S_FALSE`) refused, `used` clamped to the buffer.
- `run`: queue made by `PeekMessageW` before the thread id is published (`wake(0)` no-ops, commands wait in the channel); `CoInitializeEx` STA paired with `CoUninitialize` only on success; `work` cannot leave an interface alive past `CoUninitialize` (catch_unwind returns after its locals drop).
- Thread affinity: `IPreviewHandler`, the popup and the timer are created, used, unloaded and destroyed on the worker only; the UI side holds only `Send` data. Drop order on every `?` path after `create_popup`: handler clone, then `Session` (Unload under the call guard, Release, `DestroyWindow`).
- COM: `CLSCTX_LOCAL_SERVER` only, no aggregation; `IInitializeWithFile/Stream/Item` paths keep the NUL-terminated path alive across each call; stream opened `STGM_READ | SHARE_DENY_WRITE`; `SetWindow`/`SetRect` take locals the call only reads.
- Win32: `IsWindow`/`IsWindowVisible`/`IsIconic`/`SetWindowPos`/`ShowWindow` on handles that may be stale only fail; the loop exits when the owner or popup dies; `GetMessageW` `-1` ends the loop (`> 0`).
Fixed (this commit):
- **Stuck count missed calls made after the abandon**: `Host::drop` while the worker sat in its message loop was not counted, so a handler that then hung in `Unload` (Session drop) never held back new workers. `Shared::enter(stuck)` now counts a call that starts after the abandon, released by `exit`. Test added.
- **Timer re-arm with id 0**: with no window, `SetTimer` with an id that matches no timer makes a new one, so a failed first `SetTimer` would add a timer on every `Visible`. Re-arm only when `timer != 0`.
Known, not changed (by design, same as `html_pane`): the owned popup and the out-of-process handler's child window attach input queues across threads/processes, so a handler that stops pumping can slow input to the GPUI window (Explorer has the same exposure); `Host::start` does one `is_file` stat and one registry lookup on the caller's thread (cheap for host files; handler pane is host files only); `CoUninitialize` and the proxy's last `Release` are not under the call guard.
Checks: fmt, `cargo clippy -p disk-atlas --all-targets --all-features -D warnings`, `cargo test -p disk-atlas preview_handler` (3 pass). Lane S's ask is withdrawn; `dev` fast-forwarded from `lane-p-preview` after this commit.

## Hand-check for Julian (P5)
- With Office installed: Quick Look a .docx, .xlsx, .pptx on a normal disk: Word/Excel/PowerPoint's own preview appears in the body within a second or two (built-in view shows first); resize and move the Quick Look window; switch tabs and files; close. No stray WINWORD/EXCEL beyond the one Office keeps for previews.
- Inside a mounted disk image the built-in view shows (no handler). `DISK_ATLAS_NO_PREVIEW_HANDLER=1` shows it for host files.
- Properties on a PDF and on an Office file: Document section with title, author, pages, words.

## P6 done (2026-11-18)
- `viewport`: `render` now takes a permit (at most 2 renders in flight, whoever asks); `viewport::still(mesh, w, h, colour)` = fixed three-quarter view, straight RGBA.
- Pane: `ModelView::new_still` (no input, shaded, `Contain`), held by `Details` per model and released with it; on resize the old picture stays and a new one is drawn 150 ms after the size settles (`STILL_DEBOUNCE`).
- Thumbnails: `thumbnails::model_eligible` (STL OBJ PLY glTF/GLB 3MF, <= 48 MiB), `model_still` in `make`, tried before the shell (Windows draws its own blue STL thumbnail otherwise), cached on disk with the other thumbnails; neutral grey so one file serves both themes. Wired in `explorer.rs`.
- Checks: fmt, clippy -D warnings, `cargo test --workspace` pass (3 new tests). Dark screenshots: pane still (pyramid, torus) and list thumbnails (`shots/p6-c.png`). Light not screenshotted (P6 is not a checkpoint).
- Not built / not seen: glTF and 3MF stills (same path, only OBJ and STL seen); pane resize debounce by eye; a model inside a disk image; thumbnail grey is fixed, not themed.
- dev fast-forward: pending (P5 waits for lane S's `unsafe` review; P6 sits on top of it).

## Hand-check for Julian (P6)
- Select an .stl, .obj, .ply, .glb, .3mf in the pane: a still model appears in the well; drag the pane's width: it redraws shortly after you stop.
- Icon view / list: models show a grey render instead of Windows' own thumbnail.

## P7 part 1 done (2026-11-19); P7 is NOT finished (host persistence, incremental refresh, shared store, measurements left)
Built:
- **Index budget (S1's ask)**: `state/search.rs` `INDEX_BUDGET` 768 MB of `Index::heap_bytes` over ready indexes; each finished build enforces it, evicting the least recently *searched* index (counter stamped in `run_query` and at build end), never the current place's. Eviction sets `IndexState::Absent`, drops its dictionaries and `LastSearch` if it pointed at it; `want_index` re-queues an `Absent` source. Row added to `performance.md` caps table. Not unit-tested (needs a gpui entity); `sync_sources` `gone` path also clears dicts/used.
- **Dictionaries engine** `lib/src/search/dict.rs`: 7 fields (extension, kind, year, folder, camera, lens, label), string arena + folded copy + span table, top 64k by count, `Dict::suggest` (word-start, folded, ranked by count), `Dictionaries::of(&Index)` (skips hidden/system), `with_meta(&MetaCache)`, `from_values`, versioned save/load (hostile reader: counts checked against file length before allocating, non-increasing counts, UTF-8, no trailing bytes). 7 tests incl. every-prefix truncation. Fuzz target `fuzz/fuzz_targets/search_dicts_load.rs` (picked up by `tools/fuzz-all.sh`; not run: fuzz crate does not build on Windows). Added `Index::modified_nanos`, `MetaCache::for_each`.
- **Persisted**: `<id>.dict` beside `<id>.idx` (volumes with an identity): loaded with the index, built from it when missing/damaged, saved after a build, deleted when its index is pruned (`prune`). Host indexes have no identity so their dictionaries are built per session.
- **Suggestions** `state/search_tags.rs` `suggest_with(input, now, &[&Dictionaries])`, `Chip.count`: typed form first, then real values (extension, year, camera, lens) ranked by count, then catalogue (kind and colour-label chips carry counts; unused kinds and labels are not offered); no guessed extension/year when dictionaries exist; camera/lens guess only until a picture has been read. `camera:can`, `ext:`, `lens:`, `modified:` look in their own field. Rows show "· 1,204" in `ink3`. `Search::dictionaries(cx)` = the current place's dict + the picture dict (camera/lens from the metadata cache, loaded in the background at start and refreshed when a refine adds records). 2 app tests.
- Checks: `cargo check`, `cargo test -p disk-atlas search` (61), `cargo test -p disk-atlas-lib --lib search::` (137) pass. fmt run. clippy -D warnings on both crates passes; **workspace tests and screenshots not run** (P7 checkpoint comes with part 2).

## P7 left (do these in "P7 part 2")
- **"Name contains …" first item**: not built. The typed text already filters by name; the item needs a non-chip row (accept = close the list, keep the text). Needs a small `Suggestion` enum in the field instead of `Vec<Chip>`, or a `Spec::Name` that `Filters` ignores.
- **Folder-name dictionary is built and saved but not offered**: there is no tag for "in a folder named X". Offer it only if a `Spec` that scopes by folder name is added (the query takes one scope entry).
- **Host index persistence + incremental refresh by folder mtime** (spec 4.7): host places have no `VolumeIdentity`, so nothing is saved for them. Design: key a saved host index by the canonical root path hash (+ a flag for show-hidden), load it at start, then walk its folders comparing each folder's mtime (`Index::modified_nanos`) with the disk's, re-list only changed folders at idle priority and splice the result into new arrays (entries are pre-order, a subtree is a contiguous range: rebuild old[..start] + relisted subtree + old[end..], shifting parents). `build.rs` needs a "build a subtree from this folder" entry point. Then save again.
- **Shared index store across windows** (S2's ask): `Search` is still per window, so two windows searching one place hold two indexes. Move `indexes`, `dicts`, queue and budget into an app-wide entity in `app::Shared`; each window keeps its text, filters, generation.
- **Measure** 475k and 1M entries (dictionary build time and bytes, load time, incremental refresh) and record in `performance.md`.
- Checkpoint (◆) after part 2: fmt, clippy `-D warnings`, `cargo test --workspace`, light and dark screenshots of the search field with suggestions (both themes), rebase on `dev`, `merge --ff-only`. **dev fast-forward still pending for the whole lane** (P5's `unsafe` review by lane S; P6 sits on top).

## Hand-check for Julian (P7 part 1)
- Search a folder with photos and a few extensions, then type `canon`, `jp`, `20`, `red` in the field: values that exist are listed first with counts ("· 1,204"); a kind or colour label nobody uses is missing; nonsense text offers nothing.
- After searching Home, `C:\` and `X:\` in one session (the index budget): Task Manager stays under about 1.5 GB; going back to the first place re-indexes it with the "Indexing…" status. (S1's CPM / Seelen check is for this.)

## P8 done (2026-11-19)
- Rebased on `dev` (L7). L7 had turned `scale::radius::{ROW,FIELD,MARK}` into functions; five lane-P sites (`components/markdown.rs`, `views/office_view.rs`, `views/pdf_view.rs`) no longer compiled and now call `radius::row()/field()/mark()`.
- Glass look (L7's `Theme::edge()`, `shape`, `raised` veil): search suggestion list uses `shape.radius_large`, the highlight rim and the popover shadow; the video control bar floats on `raised` with rim and shadow (was opaque `sheet`); the scrub hover time uses the rim. Audit found no colour literals, no literal durations and no `radius::CONST` left in the P surfaces (Quick Look, pane, PDF, CSV, Office, 3D, player).
- Motion: Quick Look body (Preview and Details tabs) cross-fades in when the file or tab changes (`motion::QUICK`, keyed by generation and tab; none under reduced motion). Already present and left as is: suggestions fade, controls fade, PDF page fade, Quick Look open fade, chips.
- Also fixed `clippy::type_complexity` in `lib/src/search/build.rs` (`ScanFn` alias; newer clippy than P7 part 1 was checked with).
- Checkpoint gates: fmt, clippy `-D warnings` (workspace), `cargo test --workspace` pass. Dark screenshot of the suggestion list (`shots/p8-search-dark.png`) checked: rim and radius show. **Light screenshots not taken** (would need the OS or Settings theme flipped; the surfaces use the same tokens L7 checked in light).
- **dev fast-forward NOT done**: lane S has not reviewed P5's `preview_handler.rs` `unsafe` (ask in `lane-s.md`), and P7 part 2 is still open. Rebase on `dev` is current.

## P8 left
- The body fade is keyed by load generation: a preview that arrives later within the same generation replaces its placeholder without a fade.
- Blur is not captured by the shot tool; Julian checks glass live.

## Hand-check for Julian (P8)
- Type `re` in the search field: the list has a light rim, rounded like menus, and fades in. Open a video in Quick Look: the control bar is translucent with a rim; hover the scrub bar: the time tip has the rim.
- Arrow between files in Quick Look: content fades in rather than snapping.
- Night and Day both.

## What remains in lane P
P7 part 2 (host index persistence + incremental refresh, shared index store, "Name contains" row, measurements), then the lane's dev fast-forward after lane S accepts P5's `unsafe`.

## P7 part 2a done (2026-11-19); P7 is STILL NOT finished (shared store, "Name contains", checkpoint left)
Built (the engine and app code went into commit 80f560d, which the P8 session made with `git add -A` while this one worked in the same worktree; the measurement, clippy fix and docs are in the next commit):
- **Host index persistence + incremental refresh.** `lib/search/refresh.rs` `refresh(root, name, &old, cancel, progress) -> (Index, listed)`: a level-by-level walk (BFS, one level's folder times read in parallel with rayon); a folder whose modified time equals the saved one keeps its saved children (rebuilt as `ScanEntry`s from the old index), a changed one is `read_dir`'d again and its sub-folders are matched to saved ones by name. It runs through the ordinary builder (`build.rs` `build_scan` / `ScanSource`, `build` is a thin wrapper), so flags, kind classes, pre-order and housekeeping bits are the same as a full scan. `persist::load_by_id` (match on id only), `Index::with_identity`, `NativeFs::root_path`. A saved host index is keyed by `host_identity(root)` in `state/search.rs` (two FNV-1a runs over the canonical, on Windows lower-cased, path; `change` is zeros) and lives with the volumes' files, so `prune` covers it. `run_job` takes `host_root`: load, refresh, save, dictionaries rebuilt from the index (not saved for hosts; 214 ms at 467k).
- 5 tests in `refresh.rs` (same tree, changed folders, namesake, cancelled, root gone) + an ignored timing test (`DISK_ATLAS_REFRESH_ROOT`). Measured numbers are in `performance.md`: `C:\Windows`, 467k entries: full build 20 s warm (45 s cold), **refresh 3.8 s** with 4 folders listed again, load 29 ms, save 18 ms.
- Checks: fmt, clippy `-D warnings` (both crates, all targets), `cargo test -p disk-atlas-lib --lib search` (142), `cargo test -p disk-atlas search` (61) pass. Workspace tests and screenshots not rerun (P8 ran them just before; the checkpoint is part 2b).
- Not built or not tested: the app path (`run_job` host branch) has no unit test (it needs the cache dir and a Source); 1M-entry timings; the refresh keeps saved sizes for files edited in place in an unchanged folder; a non-UTF-8 folder name forces a re-list of its parent.
- **Watch out**: a second session was committing in this worktree at the same time (P8). Check `git log` and `git status` before starting part 2b.

## P7 left (do these in "P7 part 2b")
- Shared index store across windows (S2's ask): move `indexes`, `dicts`, `used`/`clock`, queue, running and `build_tasks` out of `Search` into an app-wide entity in `app::Shared`; each window keeps text, filters, generation, last, query tasks.
- "Name contains" first suggestion (non-chip row; see the first part-1 bullet above). Folder-name dictionary is still not offered.
- Checkpoint (◆): `cargo test --workspace`, light and dark screenshots of the search field with suggestions, rebase on `dev`, `merge --ff-only` (still waiting on lane S's review of P5's `unsafe`).

## Hand-check for Julian (P7 part 2a)
- Search Home (or any big folder) twice with the app closed between: the second start says "Indexing..." only briefly; results appear within a few seconds; a file you added to a folder since then is found, one you deleted is gone.


## P7 part 2b done (2026-11-19); P7 is DONE (checkpoint run; dev fast-forward pending lane S's review of P5)
Built:
- **Shared index store** `state/index_store.rs` `IndexStore` (an entity in `app::Shared`, made once, beside `sources`): `indexes`, `dicts`, `meta_cache`/`meta_dicts`, the budget (`used`/`clock`), the build queue, `running`, `build_tasks`, `next_serial`. It follows `Sources` and the Settings global itself. Each window's `Search` keeps text, filters, generation, last, query tasks and tells the store where it is (`report(window, current source, listing loading, searching)`; each window's current place goes first in the queue, a build waits for the first listing unless somebody is searching; `on_release` forgets the window). The store emits `IndexEvent::{Changed, Ready, Finished, Dropped(index)}`; `Search` re-emits `Changed` and `IndexReady` (so `Sizes` is unchanged), runs its query on `Finished` for its source, and drops `last` on `Dropped`. The budget keeps every window's current place. `Search::{index_state, index}` now take `cx`; `Search::new` takes the store. `IndexState` and `BuildQueue` (with its 3 tests) moved to the store file; `search::IndexState` is re-exported.
- **"Name contains "…"" row** in the search field (`components/search_field.rs`): the first row when the typed text (the last word if the whole text offers nothing) is not a `key:value` tag in the making; text matching no value offers only it. Taking it (click, Enter) keeps the text and closes the list (Enter also goes to the results); Tab and the first row by default take the best tag, not the name row. 1 test (`offers_name`).
- Folder-name dictionary: still built and saved, **not offered** (no `Spec` scopes a query by a folder name).
- Checkpoint gates: fmt, clippy `-D warnings` (workspace, all targets), `cargo test --workspace` (1017 app + 1177 lib pass, 0 failed). Screenshots dark and light with `re` (name row and "Label: Red") and `rezqx` (name row and catalogue guesses while the index still builds): `shots/p7b-{dark,light}-{re,none}.png`; light ran with an isolated `APPDATA` (settings `theme = light`).
- Not tested: two real windows sharing one place (no unit test: needs the gpui entities for sources, listing and filesystems); the shot tool drives one window. Not measured: 1M entries (475k numbers are in `performance.md`).
- **dev fast-forward NOT done**: lane S has not recorded the review of `preview_handler.rs` (P5's `unsafe`; ask in `lane-s.md`). Rebased on `dev`; run `git -C <main checkout> merge --ff-only lane-p-preview` once S accepts.

## Hand-check for Julian (P7 part 2b)
- Ctrl+F, type `holiday`: the list starts with `Name contains "holiday"`, then any real values (camera, extension, year) with counts. Type `qzx`: the name row, plus only the guesses the index cannot yet rule out; once indexing finishes, only the name row.
- Open a second window (Ctrl+N) on the same disk and search in both: "Indexing…" appears once, memory does not double (Task Manager).
- Enter on the name row moves to the results; Tab takes the first tag.

## What remains in lane P
Nothing but the dev fast-forward after lane S accepts P5's `unsafe`.

## Closed (2026-11-19)
Lanes L, S and P are finished and merged into `dev`; the stale line above is superseded: S accepted P5's `unsafe` and the fast-forward is done. Worktrees and branches removed at Julian's word.
