# X5 lane P progress

## P1: MKV, subtitles everywhere, subtitle settings (2026-11-24, Sonnet) ◆ done, merged into dev (spec 3.1, items 10 *R*, 16, 9)

Done:
- **Item 10 cause** (also in the spec's "Changes during build"): not the files. A haiku-runner ffprobe 9.1 survey of all 85 `.mkv` on `X:\` gave 13 codec combinations and no failures (Pegasus 3 = HEVC Main 1920x804 + AAC, nothing odd). The player's decode command works on it with ffmpeg 9.1 and fails with the 2013 `N-55702` build first on Julian's PATH (Python Scripts): that build decodes H.264 only (HEVC, VP9, AV1 give "Unable to parse option value -1 as pixel format"). A dev run had no current ffmpeg to find. Fix in `media/ffmpeg.rs::locate`: also search `%LOCALAPPDATA%\DiskAtlas\ffmpeg` and the usual places (WinGet packages, Chocolatey, Scoop, `Program Files\ffmpeg`, `C:\ffmpeg`); `ffmpeg::is_outdated()` lets the failure notice say "too old, plays H.264 only, `winget install Gyan.FFmpeg`". The installer bundles 9.1, so a released build is unaffected.
- **Item 16**: text tracks in MP4/MOV (`mov_text`), WebM (WebVTT), MKV (SRT/ASS) all probe and extract with a current ffmpeg (checked with real muxed files); the codec list in `probe.rs` also takes MicroDVD, SubViewer, SAMI, RealText, JACOsub, MPL2, PJS, STL, VPlayer, TTML.
- **Item 9**: eight settings under Quick Look (size, colour, background none/shadow/box + opacity, outline, font, position, override ASS), `subtitles::Style`, drawing in `media_view::cue_block` (shared with the settings page), and a live preview line under the Quick Look rows.

Checks: `cargo fmt --all`; `cargo clippy -p disk-atlas -- -D warnings` clean; `cargo test -p disk-atlas --bin disk-atlas media::` 27 passed (run with `DISK_ATLAS_FFMPEG_DIR` on ffmpeg 9.1, so the real-clip and subtitle-extraction tests ran) and `views::settings` 18 passed. One new test (`style_words_map_and_unknown_words_fall_back`), one extended (probe subtitle codecs). No workspace run (rule).

**Not driven:** no screenshot yet (a dev run was not started this session: context budget). Neither the preview line nor a box/shadow subtitle has been seen on screen, and no MKV has been played end to end in the app. Per the spec this is not accepted until a screenshot shows it. The `dev` fast-forward is NOT done: pending that screenshot.

Left (start of the next session, before P2): run `cargo run -p disk-atlas` with `DISK_ATLAS_INSTANCE=p1`, scratch `APPDATA`/`LOCALAPPDATA` and `DISK_ATLAS_FFMPEG_DIR` on a 9.1 build; one dark shot of Settings > Quick Look (preview line) and one of Pegasus 3 playing with a box-background subtitle; then `graphify update .`, rebase on `dev`, `git fetch . x5-p-quicklook:dev`.

Setup note: a current ffmpeg for dev runs is in the scratchpad of this session (`...\scratchpad\ff`); run with `DISK_ATLAS_FFMPEG_DIR` set to a folder holding ffmpeg 9.1, or install one with `winget install Gyan.FFmpeg`.

Asks for other lanes: none. No `unsafe`. No new dependency.
Julian's items addressed: 10, 16, 9 (hand-check: play Pegasus 3 and a HEVC/AV1 MKV from a dev run with a current ffmpeg installed; MP4 with mov_text; Settings > Quick Look subtitle options and the preview).

P1 close (second session): screenshots `shots/p5/p1-settings-preview-box.png` (preview line with the box background) and `p1-mkv-hevc-quicklook.png` (Pegasus 3, HEVC MKV, decodes and plays with ffmpeg 9.1). Rebased on dev (one doc conflict in "Changes during build", both sides kept) and fast-forwarded into the main checkout.

## P2: playback habits (2026-11-24, Sonnet) ◆ done (spec 3.2, Y10, Y11 item 6; items 14, 11, 12, 13, 17, 6)

Done:
- **14 autoplay**: `Player::play()` once the player opens (`media_view.rs`). Seen: opens at 0:12 playing.
- **12 skip badge**: `skip` state, centred glass pill "10 ⟳" / "⟲ 5", fades over `motion::MEDIA_SKIP` (600 ms); a repeat in the same direction inside that time restarts it and adds ("5", "10", "15"). The ⟲ ⟳ glyphs render in the default font (seen).
- **13 frame stepping**: `.` and `,` (`StepFrame`, `StepFrameBack`, bound in the panel context): pause, seek one `frame_period()` (aimed a quarter period early so an accurate seek lands on the target picture), "Frame N" chip. Seen with `,`.
- **17 volume curve**: `player::gain_for(p)` = 10^(3(p-1)), 0 is mute; the slider position is what is stored. Replaces `p*p`. One unit test.
- **11 cursor hide** (full screen only): `CursorStyle::None` on the video surface while the controls are hidden and the video plays; it returns through the existing W11 real-move wake. **Not seen**: a screenshot does not show the pointer, and full screen was not driven.
- **6 top-bar clicks**: the full-screen top bar and the Details panel now `occlude()`. **Not driven** in full screen.

Checks: `cargo clippy -p disk-atlas -- -D warnings` clean; `cargo test -p disk-atlas --bin disk-atlas -- media::player keymap` 6 passed. Screenshots `shots/p5/p2-skip-badge.png` (shot with the badge time raised to 8 s for the capture, reverted to 600 ms) and `p2-frame-step.png`.

Left for Julian's hand-check: full screen: cursor vanishes with the controls and returns on a real move; clicking the top bar or its empty strip does not pause; `.` after `,` goes forward and back by one picture.
Asks for other lanes: none. No `unsafe`. No new dependency.
Julian's items addressed: 14, 11, 12, 13, 17, 6.

## P3: fullscreen look and zoom (2026-11-24, Sonnet) ◆ done (spec 3.3, Y11; items 18 *R*, 5, 15)

Done:
- **18 black fill**: cause in the spec's "Changes during build" (the video stage painted `colors.well`). Seen: black bands round Pegasus 3 in full screen, `shots/p5/p3-fullscreen-details-glass.png`.
- **5 Details glass**: 360 px, black glass at 0.78, 12 px radius and inset, light text, 200 ms slide-in from the right (reduced motion: none), stops above the video controls. Seen in the same shot. The glass is a flat translucent fill: GPUI has no backdrop blur, same as the top bar's scrim.
- **15 zoom anchor**: wheel zoom was already pointer-anchored everywhere; `+`/`-` keys now anchor at the pointer when over the picture/pages (`zoom_by_at` in media and PDF views, `key_zoom_focus` for images).

Checks: `cargo fmt --all`; `cargo clippy -p disk-atlas -- -D warnings` clean. No new tests (visual).

**Not driven:** Ctrl+wheel and pinch (the shot tool cannot send a wheel), so item 15 is accepted from the code only; the slide-in animation mid-way; the Details panel over an image or PDF in full screen. Long names in the glass Details still cut at the edge without an ellipsis.

Left for Julian's hand-check: full screen on a video (bands black in both themes), `I` for Details (glass, controls stay full width under it), Ctrl+wheel and Ctrl+= over a point of an image, a video and a PDF.
Asks for other lanes: none. No `unsafe`. No new dependency.
Julian's items addressed: 18, 5, 15.
