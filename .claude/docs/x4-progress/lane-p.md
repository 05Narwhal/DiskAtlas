

## P3: PDF zoom, page sidebar, "Page" fit (2026-11-22, Sonnet) ◆ DONE (spec 4.3)

Done (items 2 and 3):
- **Item 3, cause first** (also in the spec's "Changes during build"): list items were page + 16 px tall and a fit change kept the scroll position in proportion, so "Page" could rest anywhere across two pages. Now in "Page" fit each item is the view's height with the page centred; `relayout` lands on the page the view was on; a wheel turn (30 px, then 320 ms ignored so trackpad coasting is one page), PageUp/PageDown and thumbnail clicks glide to the next page (`motion::STANDARD` tween, instant under reduced motion). Screenshots (dark, light): page 1 whole, nothing of the next; PageDown shows page 2 whole.
- **Item 2 zoom**: Ctrl+wheel (a Windows pinch arrives as Ctrl+wheel) zooms at the pointer (`zoom_at`: keeps the document spot under the pointer, vertical through the list offset, horizontal through the `pan` ScrollHandle). Ctrl+= / Ctrl+- / `+` / `-` zoom about the view's middle. The wheel is taken in the capture phase over the pages and stops propagation so the list does not scroll too.
- **Item 2 sidebar**: toggle button (new `pdf_sidebar.svg`) and key `S`; thumbnails in their own virtual list, rendered lazily and kept to 150; the current page ringed in `mark` and scrolled into view; click jumps; width 112 to 320 px by dragging the grip on its right edge; opens and closes over `STANDARD` (width and fade; reduced motion fades only). Key `P` is "Page" fit.
- Screenshots seen from the scratchpad (not added to `shots/`): dark with the sidebar open, Page fit, PageDown, `=` zoom; light with the sidebar and Page fit.

Checks: `cargo fmt --all`; `cargo clippy --workspace --all-targets --all-features -D warnings` clean; `cargo test -p disk-atlas --bin disk-atlas` 1135 passed (skipping `an_embedded_subtitle_track_is_extracted`, which needs `DISK_ATLAS_FFMPEG_DIR` to a current ffmpeg: the PATH one is the 2013 build). The lib crate is unchanged, so its tests and the workspace run were not repeated (a workspace run was killed for memory in P1). No new tests: the logic is scroll geometry on a GPUI list, which only a running window checks. Fuzzing: none (no parser).

**Not driven:** Ctrl+wheel and the Page-mode wheel turn (shot.ps1 has no wheel), the grip drag, a thumbnail click that changes page (my one click hit page 1's own thumbnail), the sidebar open/close mid-motion, the landscape page (page 8) in Page fit, an encrypted PDF with the sidebar.

Surprises:
- **PDF colours look red/blue swapped.** A test PDF with a fill of (0.92, 0.94, 0.98) renders pink-white in both the pages and the thumbnails. Not touched (not P3). `preview/pdf.rs::render` puts pdfium's BGRA bytes into `RgbaImage::from_raw` and then GPUI, so one of the two probably expects the other order. Worth one look with a coloured PDF before anything else on PDFs.
- A Windows dev run needs `DISK_ATLAS_PDFIUM_DIR` (I used the pinned chromium/8165 build, fetched into the scratchpad). My dev run again touched Julian's real `%APPDATA%\DiskAtlas\settings` (theme set to light for one shot); restored from a backup, `theme = dark` confirmed.

Asks for other lanes: none. No `unsafe`. No new dependency.
Julian's items addressed: 2, 3 (hand-check: Ctrl+wheel and pinch on a real PDF, the sidebar drag, Page fit with mixed page sizes and with the wheel).

Checkpoint (end of P3): rebased on `dev` and `dev` fast-forwarded with `git fetch . x4-p-quicklook:dev`. Next unit: P4.
