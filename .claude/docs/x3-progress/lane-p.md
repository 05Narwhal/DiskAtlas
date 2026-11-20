# Lane P progress (X3 preview, installer, brand)

## P1: Quick Look fallback, zoom and pan, play/pause overlay (2026-11-20, Sonnet)

Done (spec 4.1, items 13, 22, 23):
- **13**: `.log` and rotated `.log.N` open as text even when escape codes push control bytes past the sniff limit (`preview/text.rs`, `is_log_name`); a NUL still means binary. The general sniff (UTF-8, UTF-16 BOM, few controls) and the Bytes-tab fallback were already in place.
- **22** (images only): wheel zoom around the pointer, drag pan, double click toggles fit and 100 %, `0` fits, `+`/`=`/`-` step, zoom % chip that fades. New `views/zoom_pan.rs` (state and math, 3 tests), wired in `views/preview.rs::image_tab`. The texture is not re-decoded; only draw size and offset change.
- **23**: clicking or pressing `K` on a video shows a centred play or pause disc that scales in and fades out (`media_view.rs::flash_glyph`, `motion::MEDIA_FLASH`; reduced motion: fade only).

Checks: `cargo check -p disk-atlas`, `cargo fmt --all`, focused tests (4) pass. Clippy and the workspace tests not run (P1 is not a checkpoint).

**Not verified by screenshot.** No window was driven; rule 7 says the screenshot must show the behaviour. Julian's check, or the next session, must open an image in Quick Look and try wheel, drag, double click, `0`, `+`/`-`, and a video click.

Left from spec 4.1:
- Zoom and pan for **video frames** and the **3D still**. PDF pages already have their own zoom (`PdfView`); plain `+`/`-`/`0` now reach it too.
- Pinch: GPUI 0.2.2 has no pinch event; a Windows touchpad pinch arrives as Ctrl+wheel and is handled as wheel zoom.
- Large text paging: text previews are capped at `MAX_TEXT_BYTES` (256 KB) and say truncated; true paging not built.

Asks for other lanes: none. No `unsafe`.

Julian's items addressed: 13 (.log, fallback), 22 (images), 23.
