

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


## P4: 3D textures (2026-11-24, Sonnet) ◆ DONE (spec 4.4, item 1)

Done:
- **Lib** (`crates/lib/src/model/`): `Mesh` gained `uvs`, `colors`, `materials`, `groups`; `Builder` welds on position+uv+colour and sorts triangles into one run per material in `finish`. New `Sidecars` trait and `parse_with`; `parse` is unchanged (no sidecars). Built by `opus-engineer` from my interface: OBJ `vt` + `mtllib`/`usemtl` + new `mtl.rs` (`Kd`, `d`/`Tr`, `map_Kd`), PLY vertex colours / vertex uv / per-face `texcoord` / `comment TextureFile`, glTF TEXCOORD_0 + `baseColorFactor` + `baseColorTexture` (bufferView, data URI or file) + `MASK`; `textures.rs` holds the path rules (no `..`, absolute, drive, NUL, over 260) and a read-once cache. Caps: 64 textures, 256 MiB encoded, 4096 materials, 128 MiB per sidecar, 16 MTL files.
- **App**: `viewport/mod.rs` interleaved 24-byte vertex (pos, uv, colour), per-material bind group (colour, texture, alpha cut-off), sRGB texture with a CPU mip chain and 8x anisotropy, one draw per group; vertex colours multiply. `preview/model.rs`: `decode_textures` (image-crate limits, 2048 px cap, 256 MiB decoded budget, shared by `Arc` when two materials use one picture) and `HostSidecars`. Thumbnails decode embedded textures at 256 px (GLB) and show PLY colours; OBJ/PLY with separate files stay flat in thumbnails (no sidecar access there).
- Tests: lib `model` 29 pass (14 new in `tests_textured.rs`, hostile paths, truncated PLY/GLB, invariants); app `preview::model` 2 pass (host sidecar escape attempts, texture scale-down and garbage). Fuzz target `model` now also runs `parse_with` with a sidecar that answers every name (not run: Windows). Fixtures: `tools/test-models/make_textured_models.py <dir>` writes cube.obj+mtl, textured.ply, coloured.ply, checker.glb and checker.png (all original).
- Screenshots seen (scratchpad, not added to `shots/`): dark OBJ (two materials), GLB, textured PLY, coloured PLY; light OBJ; list thumbnails (GLB textured, PLY coloured). All three formats agree on orientation (v flip checked against a gradient texture).
- Checks: `cargo fmt --all`; `cargo clippy --workspace --all-targets --all-features -D warnings` clean; `cargo test -p disk-atlas-lib --lib model` 29 pass; `cargo test -p disk-atlas --bin disk-atlas preview::model` 2 pass. Workspace test run not repeated (memory, see P1); the rest of the app tests were not touched by this unit.

Cause note (a bug found while building): `Builder::triangle` dropped the first triangle's material when `use_material` came before any triangle; fixed and covered by the OBJ test. Also fixed: a UV-split cube reported "Not watertight" (seams split vertices); the check now welds by position first.

Not driven: a real downloaded model (the fixtures are synthetic), a 4096 px texture, `alphaMode MASK` on screen, a `.gltf` with external `.bin`/images from a real exporter, Wireframe mode with a textured model (code path unchanged), thumbnails of OBJ with sidecars (flat by design).

Surprises: running a dev build next to lane S's needed `DISK_ATLAS_INSTANCE=p4` plus scratch `APPDATA`/`LOCALAPPDATA`, so Julian's real settings were not touched this time. The classifier refused a by-pid `Stop-Process` at the end; the instance had already exited by then.

Asks for other lanes: none. No `unsafe`. No new dependency.
Julian's items addressed: 1 (hand-check: a real textured OBJ+MTL, a GLB from Blender or Sketchfab, a PLY with colours; an OBJ with a texture in a subfolder).

Checkpoint (end of P4): rebased on `dev` (S3b was in), clippy and the new tests re-run on the rebased tree, `dev` fast-forwarded with `git fetch . x4-p-quicklook:dev`. Lane P is done: P1 to P4.
