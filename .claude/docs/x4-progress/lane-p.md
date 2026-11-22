# Lane P progress (X4 Quick Look)

## P1: video player, loading animation (2026-11-21, Sonnet) ◆ (spec 4.1)

Done:
- **24 MKV, cause first** (also in the spec's "Changes during build"): the dev run found a 2013 `ffmpeg` (`Python313\Scripts`, libavcodec 55) on PATH. The probe works, the decoder has no HEVC/VP9/AV1, no frame ever arrives, the poster sat there like a hung player. With the pinned ffmpeg 9.1 h264, HEVC 10-bit, cover-attached and subtitled MKVs decode to the exact byte counts. The log's "ffmpeg took too long" lines are selection changes cancelling a preview, not timeouts.
  - `media/ffmpeg.rs::locate`: a build with libavcodec 58 or newer wins over an earlier older one (test: version parse). With no recent build the first found is used and a warning logged.
  - `media/probe.rs`: `VideoInfo.index` and `AudioInfo.index`; `media/player.rs` maps `-map 0:<index>` instead of letting ffmpeg choose (test: cover first, subtitle between, hostile index).
  - `Player::video_failed()`: nothing decoded from the start of the file. `media_view.rs::failure` shows "The <codec> picture of this video could not be decoded." over the poster. Screenshot-verified with the 2013 ffmpeg and an HEVC MKV (the exact failure Julian saw, now explained).
- **15 volume slider**: cause: the drag listener lived on the root's `on_mouse_move`, which GPUI only calls while the root is hovered, and the control bar uses `.occlude()`; so a drag over the bar (the only place the slider is) stalled. Drags (volume, scrub, pan) now follow the pointer through `window.on_mouse_event` registered from a canvas while a drag is on. The wheel over the volume track changes the volume (5 % a notch, `metrics::MEDIA_VOLUME_WHEEL_STEP`). Screenshot: dragged from full to about a quarter over the bar.
- **4 controls threshold (W11)**: `pointer_moved`: a move event that did not move is ignored; controls that have hidden need 6 px from where the pointer was when they hid (`MEDIA_WAKE_DISTANCE`); clicks and keys wake them (`wake`). Screenshot: a 3 px move left them hidden, a 20 px move brought them back; a debug log run confirmed the event path (15 px from the anchor woke them).
- **16 video zoom**: Ctrl+wheel (a Windows pinch arrives as Ctrl+wheel), `+`/`=`/`-`, `0` fit (through the panel's existing zoom actions), double click toggles fit and 100 % (takes back the first click's play/pause), drag pans when zoomed, percentage chip. `ZoomPan::filling()` (cap off) so a small video fills the stage like before. The GPU scales the texture. Screenshot: `=` x4 zoomed, `0` fitted again. Ctrl+wheel, double click and pan were not driven (`shot.ps1` has no wheel).
- **19 loading animation**: new `components/busy.rs::loading` (a thin indeterminate bar under the text, `motion::BUSY_PASS`, still when motion is reduced), used for "Reading this file…", "Reading details…" and the PDF "Opening…". **Not seen in a screenshot** (the state is too short to catch on these files).

Checks: focused tests (21: media, zoom_pan) pass; `cargo fmt --all`; `clippy -p disk-atlas --all-targets --all-features -D warnings` clean. Dark and light screenshots of a playing MKV taken. **Not run:** `cargo test --workspace` (the first attempt was killed by the system for low memory; Julian then asked to continue with focused checks only). **`dev` fast-forward pending**: branch `x4-p-quicklook`, rebase on `dev` and the workspace test run are left for the next session with memory to spare.

Surprises:
- The only `ffmpeg` on Julian's PATH is the 2013 one. For a dev run set `DISK_ATLAS_FFMPEG_DIR` to a current build (the pinned 9.1 from `tools/package-windows.ps1`); the installed build bundles it.
- The control bar looks translucent over the picture (pre-existing: `raised` colour over video), in both themes. Not changed.
- Space in the Quick Look window currently closes it rather than pausing (spec W10 says play/pause when windowed it should close; not P1's item, P2 owns the fullscreen keys).
- `cargo fmt` rewrote `media_view.rs` to LF line endings in the working tree (the index is LF); other files in the tree are CRLF checkouts.

Left from 4.1: nothing, apart from the unseen loading bar and the undriven Ctrl+wheel/double click/pan.

Asks for other lanes: none. No `unsafe`. No new dependency.

Julian's items addressed: 24, 15, 4, 16, 19 (hand-check: Ctrl+wheel zoom and double click on a real film; the loading bar on a slow file; an HEVC or AV1 MKV with a current ffmpeg).

## P2: fullscreen and subtitles (2026-11-22, Sonnet): PARTLY DONE, resume as P2 again (spec 4.2)

Done (committed):
- `media/subtitles.rs`: SRT, WebVTT and ASS/SSA parsed into `Cue {start, end, text, align (numpad digit), pos (fractions via PlayRes), bold, italic}`; capped (16 MB input, 100k cues, 2000 chars a cue, times under a day); `active(cues, t)` for overlapping cues; `sidecars(dir, video_name, folder_names)` (same base name, `.srt/.ass/.ssa/.vtt`, optional language between), `language_name`. 4 tests (formats, ASS position and drawings, hostile text, active, sidecars).
- `media/probe.rs`: `Probe.subtitles: Vec<SubtitleInfo {index, codec, kind: Text|Bitmap, language, title}>` (text: subrip/srt/ass/ssa/webvtt/mov_text/text; bitmap: PGS, VobSub, DVB, xsub; others left out). 1 test.

NOT done (all of W10 and the rest of W13). What I found, so the next session starts building:
- **GPUI 0.2.2 fullscreen works on Windows** (`window.toggle_fullscreen()`, `window.is_fullscreen()`; `platform/windows/window.rs:238`): it strips caption/frame styles and `SetWindowPos`es to the monitor's physical bounds (no TOPMOST, so the taskbar hides by the normal fullscreen rule: verify with a screenshot). No stop-and-ask. No `unsafe` needed from us.
- Quick Look is an aux window: `AuxFrame` (`views/aux_window.rs` `Render for AuxFrame`) draws the 40 px title bar plus `colors.sheet` body around `QuickLookPanel` (`views/preview.rs`). Fullscreen plan: (1) `AuxFrame::render`: when `self.full_screen && window.is_fullscreen()` render only the body on black (`gpui` black; add a theme value, no literal), keeping the `AUX_WINDOW` key context and focus; (2) `QuickLookPanel::render`: when `window.is_fullscreen()` skip `render_header` and the well's margin/rounding, fill the window, add the overlay top bar; (3) top bar: absolute, 64 px, gradient scrim (dark to transparent, alpha), content: kind tile, name, "N bytes" + kind (`meta_text` has both), Details toggle (right-hand overlay panel using `details_tab`), always on top (the `ql_keep_on_top` setting, as the title bar's pin does), leave fullscreen (`icon::CONTRACT`), close. It shows when the pointer is in the top 64 px (`on_mouse_move` on the panel root; the media control bar `occlude`s, so also start the hide timer from the bar's `on_hover(false)`), slides down 200 ms ease-out (`with_animation`, a `motion` constant, reduced motion = no slide), hides 1.5 s after the pointer leaves it (a generation-counted task). Light-on-dark colours must not follow the theme (ink2 is dark in light mode): use `colors.on_mark` on the scrim.
- Keys (`keymap.rs` `quick_look` actions, bindings near line 778): Space is bound to `quick_look::Close` and Escape to `Close`. Add actions `Escape` (fullscreen: `toggle_fullscreen`, else close) and `Space` (fullscreen: `with_player(MediaView::toggle)`, nothing else; windowed: close). `Close` stays for the menu.
- Subtitle build plan: `ffmpeg.rs` gets `extract_subtitle(path, stream_index, ass: bool)` through `run_capped` (`-map 0:<i> -c:s ass|srt -f ass|srt pipe:1`, cap `subtitles::MAX_INPUT`, background thread). `Player` gets a burn-in stream (atomic, -1 none) read in `seek`: with it the video child uses `-filter_complex "[0:<v>][0:<s>]overlay,fps=...,scale=...[v]" -map "[v]"` and the view seeks to its position after changing it. `MediaView`: a `SubState {choice: Off|Embedded(i)|Sidecar(i), cues: Arc<Vec<Cue>>}`, cues loaded off the UI thread; in `render` draw `subtitles::active(cues, position)` over the stage: white text, a 4 to 8 copy black outline offset 1.5 px, size from the stage height (about 4.5 %), `align` picks the corner/centre, `pos` an exact anchor, bottom lines lifted above the control bar while it shows; the CC button joins the control bar and opens a small menu (Off, then tracks as "<language name> · <title>", sidecars as "<name> (file)"); the choice's language is saved in a new hidden setting `ql_subtitle_lang` (`hidden(...)` in `state/settings.rs`, read with `text_of`) and chosen again for the next video that has it.
- Sidecars need the folder's file names: `Subject.host_path` gives the directory for host files (list it with `std::fs::read_dir`, background thread); a video inside a disk or image has no host directory, so sidecars only for host files unless the source's directory listing is reachable from the provider (check `PreviewProvider::load`'s `source`).
- Space in the windowed window closes (kept), per W10.

Checks run: see the end of this entry. Not run: workspace tests, clippy (no code beyond the two modules changed). `dev` fast-forward pending (P1 and P2 are not at a checkpoint yet; the checkpoint is the end of P2).

Asks for other lanes: none. No `unsafe`. No new dependency.
Julian's items addressed so far: 18 (the engine half only; nothing visible yet), 17 not started.

Checks run: focused `cargo test -p disk-atlas --bin disk-atlas media::` 23 passed (5 new); rustfmt on the two files. Clippy not run: the new `subtitles` items are unused until the player draws them, so `-D warnings` dead-code would fail until the next session wires them.

## P2 session 2: fullscreen (2026-11-22, Sonnet): fullscreen DONE (W10), subtitles still to do, resume as P2 again (spec 4.2)

Done (item 17):
- **Fullscreen Quick Look** (`views/preview.rs`, `views/aux_window.rs`): the aux frame draws the body alone on black when `full_screen && is_fullscreen()`; the panel drops its header and well and fills the window. Top bar (`full_bar`): kind tile, name, "<kind> · N bytes", Details toggle (right-hand overlay with the Details rows, also key `I`), pin (`ql_keep_on_top`), leave fullscreen, close; dark gradient scrim (`Colors::scrim`, `on_mark` text so it ignores the theme). Shows when the pointer is in the top 64 px (window-level mouse listener from a canvas, so the player's occluding control bar does not hide moves), slides 200 ms ease-out (`motion::QUICK_LOOK_BAR_SLIDE`), slides up 1.5 s after the pointer leaves (`QUICK_LOOK_BAR_HIDE`, generation-counted); reduced motion = no slide.
- Keys: new actions `Escape` (fullscreen: leave; else close) and `Space` (fullscreen: play/pause; else close), `FullDetails` (`I`). `Close` kept for the menu.
- Screenshot-verified in dark (1920x1080 monitor): over the taskbar, black-free picture, bar down with the pointer in the top zone, Details panel, Escape back to the windowed player (`shots/p5/p2-*.png`). **Not seen:** the hide after 1.5 s (`p2-full-hidden.png` was captured but not looked at), the light theme, the slide mid-motion. Space-to-pause in fullscreen was not keyed (a click toggled play).
- Details panel is 440 px wide; long values (Data fork bytes) can still clip.
- `Colors::stage()` (black) and `Colors::scrim(alpha)` are the new theme values.

Left of P2: all of **W13** (subtitles): the engine half (`media/subtitles.rs`, probe tracks) is committed and unused, so `cargo clippy -D warnings` fails on dead code until it is wired. Build plan is in the P2 entry above (ffmpeg `extract_subtitle`, `SubState`, drawing over the stage with outline, CC button and menu, `ql_subtitle_lang`, sidecars for host files, burn-in for bitmap tracks via `-filter_complex overlay` in `Player`). Subtitle lines must sit above the control bar while it shows; in fullscreen the scrim bar does not matter.
Also left: light-theme fullscreen screenshot, workspace tests, clippy and the `dev` fast-forward (checkpoint is the end of P2).

Asks for other lanes: none. No `unsafe`. No new dependency.
Julian's items addressed: 17 (fullscreen, hand-check: Win+E not involved; try it on a second monitor and with the taskbar set to auto-hide), 18 not yet.

## P2 session 3: subtitles (2026-11-22, Sonnet): P2 DONE (W10 and W13, spec 4.2)

Done (item 18):
- `media/ffmpeg.rs::extract_subtitle(path, stream, ass)`: `-map 0:<i> -c:s srt|ass -f srt|ass pipe:1` through `run_capped` (cap `subtitles::MAX_INPUT`, 180 s: ffmpeg reads the whole file for one track). Test (ffmpeg-gated): a track muxed into an MKV comes back as parseable SRT and ASS; a missing stream is an error.
- `media/subtitles.rs`: `Track`/`Source` (Text{stream, ass} | Bitmap(stream) | File(path)), `embedded_tracks`, `file_tracks`, `preferred(tracks, remembered)`; labels "<Language> · <title>", "Track N", "<Language> (file)". SRT/WebVTT: a cue is italic or bold only when every line is (one `<i>` line had made the whole cue italic; seen in the first screenshot, fixed).
- `media/player.rs`: `set_burn_in(Option<stream>)`; at the next seek the video child uses `-filter_complex "[0:v][0:s]overlay,fps,scale[v]" -map "[v]"` (no `-sn`, which would drop the stream the graph reads). Test: the graph string.
- `views/media_view.rs`: `Subs` state (tracks, choice, cues, generation, loading/failed, menu open). Cues load on a background thread (stale results dropped by generation); `subtitle_layers` draws `subtitles::active(cues, position)` over the stage: `on_mark` letters over eight `stage` copies 1.5 px away, size 4.5 % of the stage height (min 14 px), nine places by numpad alignment (an ASS `\pos` picks the nearest of the nine, so no exact anchor), bottom lines rise above the control bar with its fade (`shown`). Repaints when the set of cues showing or the stage size changes (the tick checks both; fullscreen re-sizes the text). CC button in the control bar (video with at least one track), menu above it: Off, then each track; the chosen row notes "Loading…" or "Could not be read"; opens with a 200 ms fade (none under reduced motion); a click on the picture closes it; opaque `sheet` background. Menu keeps the controls up while open.
- Sidecars: host files only, from `read_dir` of the file's folder on a thread (a staged copy's folder holds nothing else), capped to 16.
- Remembered language: hidden setting `ql_subtitle_lang` ("English", or "off"); the first track in that language is chosen for the next video (the video's own tracks first, then again when the sidecar scan arrives, unless the user has chosen).
- New: `assets/icons/media_cc.svg`, `icon::MEDIA_CC`, six `metrics::MEDIA_SUBTITLE_*` values.

Screenshot-verified (`shots/p5/p2-subtitles-*.png`): dark, windowed (SRT two lines, no italics after the fix), dark fullscreen (text scaled up, above the bar), light with the CC menu open, an ASS `{n8}` cue at the top. Menu lists "English / French / English · Signs / English (file)" for my test MKV (two SRT, one ASS, one `film.en.srt`). The remembered language reopened the next video with English already on.

**Not verified:** bitmap burn-in (PGS/VobSub): I had no sample and ffmpeg cannot make one from text, so only the filter graph string is tested. Seeking with input `-ss` can miss a picture subtitle that began before the seek point. WebVTT and mov_text tracks were not made (the SRT path is shared: both extract to SRT). ASS styling beyond bold, italic, alignment: none (spec said basic). A file inside a disk or image has no host folder, so no sidecars for it.

Checks: `cargo fmt --all`; `cargo clippy --workspace --all-targets --all-features -D warnings` clean; focused `media::` (26) and `views::media_view` tests pass with the pinned-style ffmpeg 9.0.2 via `DISK_ATLAS_FFMPEG_DIR`. Workspace test run: `cargo test --workspace` passed (1131 app, 1365 lib); after the rebase on `dev`, clippy workspace clean and the app's 1136 tests pass.

Surprises:
- My dev run wrote `ql_subtitle_lang` and (for the light shot) `theme = light` into Julian's real `%APPDATA%\DiskAtlas\settings`; both put back (backup restored, the new key removed).
- Escape with the CC menu open closes Quick Look, not just the menu (only a click on the picture closes it).
- Clicking the control bar (scrub, play) does not close the menu.

Asks for other lanes: none. No `unsafe`. No new dependency.
Julian's items addressed: 17 (fullscreen, session 2) and 18 (this session). Hand-check: a real film with PGS (burn-in) and with an ASS styled track; a Quick Look on a video inside a disk image (no sidecars there by design); fullscreen on a second monitor.

Checkpoint (end of P2): rebased on `dev` (one conflict, the spec's "Changes during build", both sides kept) and `dev` fast-forwarded with `git fetch . x4-p-quicklook:dev` (the main checkout is on `lumen-select`, so no `merge --ff-only` there; its working tree was not touched). Next unit: P3.

