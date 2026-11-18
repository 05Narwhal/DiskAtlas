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

## P3 left (next session: "unit P3, part 2")
1. **The player** in Quick Look (`MediaPreview.path` is the file; it carries `#[allow(dead_code)]` until used): video frames via `ffmpeg -ss t -i f -f rawvideo -pix_fmt bgra -vf scale=<fit, max 1920 wide>` piped into a GPUI `RenderImage` per frame (release the old with `drop_image`; *verify* and record the per-frame cost); audio via a second ffmpeg to `f32le` 48 kHz stereo into a `cpal` stream built on its own thread (Stream is not `Send`); the audio clock drives video; seek = restart both children; controls: play/pause (click, K), scrub with hover time, ±5 s (←/→), volume, mute (M), loop, elapsed/total, fade after 2 s idle. Children go through `ffmpeg::command` and `job::adopt`; kill on drop and on leaving the file.
2. Video thumbnails inside disks (icon view): same path, `ffmpeg::poster` on a staged copy (host files keep the shell thumbnail).
3. Properties Media section: wire `MediaPreview::facts()` through L5's `MetaProvider` — L5 is not on `dev`, so **ask for lane L**: call it when L5 lands.
4. The poster from the shell thumbnail when ffmpeg is missing: not built (Subject had no host path before; it does now, so a `shell` thumbnail call can use `host_path`).
5. Checkpoint (◆): fmt, clippy, `cargo test --workspace`, light and dark screenshots of Quick Look on a video, an audio file and with ffmpeg missing (`DISK_ATLAS_FFMPEG_DIR` pointing at an empty dir does not hide PATH; rename or clear PATH for the run), then rebase on `dev` and fast-forward.
- dev fast-forward: not done (P3 not finished).

## Hand-check for Julian (after P3 part 2)
- Install ffmpeg or put `ffmpeg`/`ffprobe` beside the exe; open an .mp4, .mkv, .mp3 with cover art in Quick Look: poster, facts. With ffmpeg absent: the "Install ffmpeg" notice.
