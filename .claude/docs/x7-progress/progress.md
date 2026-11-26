# X7 progress

One session at a time, units in order (`../x7-lanes.md`).

| Unit | State | Notes |
|---|---|---|
| U1 | done | session 1 (Opus), 2026-11-25 |
| U2 | done | session 2 (Opus), 2026-11-25 |
| U3 | done, waiting on Julian | sessions 3 to 6 (Opus): cadence fix in; the rest is at scan-out or in GPUI's present (stop-and-ask); Julian's step 2 and the GPUI decision in `hand-check.md` |
| U4 | done | sessions 7 and 8 (Sonnet): workflows, packaging scripts, CI; Linux clippy, tests and packages checked in WSL; macOS only in CI |
| U5 | done | session 9 (Sonnet): docs, export check, `bump.ps1`, Julian's checklist in `lane-r.md` |
| U6 | done | session 10 (Sonnet): final checks green; `hand-check.md` for Julian |

## Log

### U1 (session 1, Opus, 2026-11-25)

- Item 1: skip chevrons without the circle (`views/media_view.rs` `Skip`, `skip_ripple`; tokens in `theme/motion.rs`, `theme/mod.rs` metrics, `Colors::media_shadow`). Tests: `the_skip_chevrons_hold_then_fade`, `the_chevrons_light_one_after_another`, `a_repeated_skip_adds_up_and_restarts_without_a_jump`.
- Item 2: Details tab is a variable-height `list()` whose values wrap (`views/preview.rs` `detail_row`); Properties header name wraps and the header grows (`views/properties.rs`). Cause and fix lines in the spec's "Changes during build".
- Checked: clippy `-D warnings` on `disk-atlas`; tests `media_view`, `properties`, `facts`; the dev build on a generated 60 s H.264 file named "Pegasus 3 2026 1080p Chinese WEB-DL H264 AAC-PegasusReleaseGroupWithAVeryLongName.mp4". Dark shots in `shots/x7/`: `u1-skip-forward-dark.png`, `u1-skip-back-dark.png` (mid-run), `u1-details-fullscreen-dark.png` (the glass, 1920x1080), `u1-details-narrow-dark.png` (smallest Quick Look window), `u1-properties-narrow-dark.png`. Settings file backed up and restored.
- Not checked: light theme (U6), reduced motion by eye (covered by the tests), the skip on Julian's own films.
- For Julian, by hand: press Right and Left a few times fast in a playing video: the chevrons should run without jumping and the count should add.
- Seen, outside U1 (spec "Changes during build"): three other places clip long text with no `…` (same GPUI cause), and the Details tab's page under the full-screen top bar.

### U2 (session 2, Opus, 2026-11-25)

- Item 3: a black Win32 backdrop under full screen (`platform/fullscreen.rs`; `close_window` drops it at once). A monitor-sized backdrop made the shell state 2 again, so it covers only the bottom row; decision and measurements in the spec's "Changes during build" and `u2-probe.txt`. The main window's F11 gets it too. `unsafe`: `CreateWindowExW`, `RegisterClassW`, `SetWindowPos`, `ShowWindow`, `DestroyWindow` and reads, each with `// SAFETY:`, reviewed in-session.
- Checked: clippy `-D warnings` on `disk-atlas`; test `the_backdrop_is_the_monitors_bottom_row_only`; `tools/frame-probe/backdrop.ps1` on the dev build (shell state 5 throughout, bottom row black, Alt+Tab, Win+D, Escape, Ctrl+W). Screenshot `shots/x7/u2-fullscreen-dark.png`. Settings file backed up and restored.
- Not checked: the NVIDIA overlay notices, a second monitor, Keep on top turned off while in full screen (the watch clears the backdrop's topmost; not run).
- For Julian, by hand: full screen on a video, look at the bottom edge (black, no wallpaper) and whether the NVIDIA overlay shows a notice.

### U3 (session 3, Opus, 2026-11-25), in progress

- Step 1 done: the tearing band is not in the composed picture (ddagrab strips, `tools/frame-probe/tear.ps1` + `tear.py`, numbers in `u3-probe.txt`, cause line in the spec). So it is at scan-out.
- Step 3 measured: the shown cadence is uneven (`{1: 38, 2: 104, 3: 37}` vblanks per picture windowed, `{1: 22, 2: 134, 3: 22}` full screen; even would be all 2). Cause line in the spec: `MediaView::tick` (`views/media_view.rs:288`, `:607`) runs on a free `background_executor().timer`, not GPUI's frame clock.
- **Next:** build the cadence fix (tick on GPUI's frame while playing, choose the frame for the coming vblank; read gpui-0.2.2's `request_animation_frame` / `on_next_frame` first), rerun `tear.ps1` on `target/x7-probe/clip2` (expect all 2s), then the main window's nonstop 60/s presents (step 3's second half). The clip cut is in `target/x7-probe/clip2/`; recreate with the ffmpeg line in `u3-probe.txt` if gone.
- **Asked of Julian (step 2), waiting:** play `X:\Documents\Videos\Video tekmovanje konec 1.mp4` from about 2:38 windowed in another player (ffplay: `%LOCALAPPDATA%\DiskAtlasfmpeg` has none, so Films & TV or VLC) and say if it tears there; then set G-SYNC to "full screen only" once and say if Disk Atlas still tears windowed. Tearing only in Disk Atlas under G-SYNC windowed points at GPUI's sync interval 0, which is stop-and-ask (vendored, patched GPUI).
- Settings file backed up and restored. No Disk Atlas left running.

### U3 (session 4, Opus, 2026-11-25), still in progress

- Second cause of the choppiness, and the fix: the audio clock moved a device buffer at a time (spec "Changes during build"). `media/player.rs`: `Av::filled`, `filled_at`, `take_frame_for`. `views/media_view.rs`: `Cadence`, `on_frame` chain on `Window::on_next_frame`, `TICK_PLAYING` gone. Tests: `the_cadence_moves_new_frames_to_mid_vblank`, `a_missed_vblank_does_not_stretch_the_period`.
- Probe (release, clip2): full screen `{1: 7, 2: 166, 3: 6}` (was `{1: 22, 2: 134, 3: 22}`), the odd ones only while the lead settles; windowed `{1: 15, 2: 152, 3: 11}` (was `{1: 38, 2: 104, 3: 37}`), isolated 3-1 pairs throughout. Numbers in `u3-probe.txt`; `tools/frame-probe/runs.py` prints the runs in order.
- Checked: clippy `-D warnings` on `disk-atlas`; tests `media` (36). Settings file backed up and restored (the probe had changed it). No Disk Atlas left running. No screenshot: nothing visible changed but the motion.
- **Next, in order:** (1) the windowed 3-1 pairs: log `Cadence` margins and the draw time of a new frame; a margin near 0 or `period` means the choice, a long draw means a missed composition (then the texture upload, `RenderImage` per frame, is the suspect; reuse one texture only if GPUI allows it from outside). (2) Step 3's second half: the main window's nonstop 60/s presents. GPUI 0.2.2 `window.rs:1036` presents for a second after input while active, and every `request_frame` with `needs_present`; find what keeps ours dirty or presenting (trace with `tools/frame-probe/present.ps1`). (3) Julian's step 2 answer (still waiting, see session 3), then `x7-progress/hand-check.md` lines for item 4.

### U3 (session 5, Opus, 2026-11-25), still in progress

- (1) The windowed 3-1 pairs: not ours. A per-beat trace (`tracing::trace!` on target `media_cadence` in `MediaView::tick`; on with `RUST_LOG=info,disk_atlas=debug,media_cadence=trace`) shows every frame taken 2 beats apart, 7 to 9 ms past due, paint 1 to 2 ms, beat to end of paint 1 to 4 ms; the screen still shows ~1 pair in 15 pictures. VLC on the same clip windowed is worse (`{1: 26, 2: 77, 3: 32, 4: 6}`). Spec line written; better needs GPUI's present changed (stop-and-ask).
- (2) The main window's 60/s: the storage bar's indexing glow during the X: scan (no index service, the scan runs minutes). Designed motion; with it off the pairs were the same. Decision in the spec: left as it is.
- Seen: UI-thread stalls of 40 to 140 ms while the scan runs (beat gaps; one picture held 5 to 9 vblanks). Not traced yet.
- Checked: `cargo fmt`, clippy `-D warnings` on `disk-atlas`, tests `media` (36). Settings file backed up and restored after each run (one run added `motion = reduced`). No Disk Atlas or VLC left running. Numbers in `u3-probe.txt`; runs in `target/x7-probe/tear6..8`, `vlc1`.
- **Next, in order:** (1) the UI-thread stalls: run `tear.ps1` with the beat trace and `DISK_ATLAS_FRAME_TRACE=1`, find which foreground task runs in a gap (likely the scan's batches into the sizes/storage model; a batch over a frame's budget gets split or moved off the UI thread, rule 4). (2) Julian's answers: step 2 (session 3) and the GPUI decision (notified this session). (3) `x7-progress/hand-check.md` lines for item 4, then U3 done and U4 (Sonnet).

### U3 (session 6, Opus, 2026-11-25), done (Julian's answers outstanding)

- The UI-thread stalls: not reproduced. `tear9` (fresh release launch, beat trace, frame trace) has no beat gap over 30 ms during play; only 34 and 52 ms at the F11 switch (swap-chain resize). A 9-vblank hold on screen had the app's frames even around it: present path, like the pairs. Spec line written; numbers in `u3-probe.txt`.
- `x7-progress/hand-check.md` started with item 4's eye steps and the GPUI yes/no. Items 1 to 3 go in at U6.
- Seen: Julian's `Cargo.toml` now takes the atlas crates from crates.io (`26.0.2-a`); the release build passed with them (one future-incompat note from a dependency). Not staged.
- Settings file backed up and restored (the probe adds history lines). No Disk Atlas left running. `target/x7-probe/*.raw` hold about 4 GB of grabs; safe to delete once item 4 is closed.
- **Next:** U4 (Sonnet). If Julian answers step 2 or the GPUI question first, record it under the spec's "Changes during build"; a yes to a patched GPUI is its own unit before U6.

### U4 (session 7, Sonnet, 2026-11-25), in progress

- Written: `tools/package-linux.sh` (+ `linux-install.sh`, `packaging/linux/diskatlas.desktop`): tar.gz, .deb, AppImage; `tools/package-macos.sh <arm64|x86_64>`: ad-hoc signed .app in a .dmg; `tools/dependencies.sh`: pinned URLs and SHA-256 for PDFium (Linux, macOS universal), ffmpeg (Linux 7.0.2 static, macOS 9.1 x64 and arm64) and appimagetool 1.9.1; `tools/changelog-notes.sh` (release notes from `CHANGELOG.md`, tested on a sample; lives in `tools/`, not `tools/release/`, because the export leaves that folder out); the Windows script now also writes the portable zip (run: 97.6 MB, `dist/` is ignored). `THIRD-PARTY.md` lists what ships per platform.
- `release.yml`: verify tag against `Cargo.toml` and build notes; Windows x64, Linux (ubuntu-22.04), macOS arm64 (`macos-latest`) and x86_64 (`macos-15-intel`) jobs; one draft release with `SHA256SUMS.txt`. `ci.yml`: clippy and tests on all three OSes; the compiler pinned to 1.98.0 through `RUST_TOOLCHAIN` (kept equal in both files, no `rust-toolchain.toml`, so Julian's rustup is not asked for a second toolchain). `actionlint` passes on both.
- Code: the Linux packages keep ffmpeg, ffprobe and `libpdfium.so` in `/usr/lib/disk-atlas`; `media/ffmpeg.rs` (`packaged_lib_dir`) and `preview/pdf.rs` look there on unix.
- **Found by the WSL build:** the app did not compile on Linux (`forget_wpd_twins` used a Windows-only field). Cause and fix line in the spec; the fix is in `state/sources.rs`. A full `cargo clippy --workspace --all-targets --all-features -- -D warnings` on Linux runs in WSL (`~/da-x7`, target `~/da-x7-target`, log `~/da-x7-clippy.log`); more Linux-only failures may show.
- **Next, in order:** (1) the WSL toolchain is nightly with no clippy (the first run failed on that): `wsl -d kali-linux -- bash -lc 'rustup component add clippy'`, rerun the clippy line in the background (it takes a while), read `~/da-x7-clippy.log`; fix what is Linux-only (one spec line each), re-sync with `tar --force-local -cf - crates | wsl -d kali-linux -- bash -lc 'tar -xf - -C ~/da-x7'`; (2) `cargo test --workspace` in WSL, same way (tests failing only on Linux are CI failures to fix or gate); (3) build release there (`~/da-x7-target/release` has the binaries once the fix compiles) and run `PACKAGE_DIST=~/da-x7-dist tools/package-linux.sh` in `~/da-x7`: check the tar.gz, `dpkg-deb -c`, `./*.AppImage --appimage-extract-and-run --version` or a launch under WSLg, and `install.sh` into a scratch root; (4) macOS cannot run here: say so in U5's docs; (5) then U4 is done; U5.
- Not checked yet: the Linux packages end to end, the macOS script (CI only), Windows on Arm (not built: no pinned ffmpeg for it).

### U4 (session 8, Sonnet, 2026-11-25), done

- WSL now has toolchain 1.98.0 (the pinned one; the default nightly there reports lints 1.98.0 does not). Linux clippy `-D warnings` on the workspace: clean after `#![cfg_attr(not(windows), allow(dead_code))]` in `main.rs`, three small fixes (`platform/hover_guard.rs`, `platform/integration.rs`), see the spec. Linux tests: 1145 app and the lib tests pass after gating two Windows-only assertions (`state/settings.rs`, `search/refresh.rs`).
- Linux packages built and inspected (tar.gz, .deb, AppImage); the binary starts under X11, panics under WSLg's Wayland (GPUI, environment). `install.sh` takes `DESTDIR` now; install and uninstall into a scratch root checked.
- Windows after the edits: `cargo clippy -p disk-atlas --all-targets --all-features -- -D warnings` 0 errors; `search::refresh` and `settings` tests pass; `cargo fmt --all --check` clean. Not run on Windows: the full workspace tests (U6).
- WSL copies (`~/da-x7`, `~/da-x7-target*`, `~/da-x7-dist`) can be deleted when U4 is no longer needed; they hold several GB. The WSL copy uses Julian's uncommitted `Cargo.toml` (crates.io atlas crates); the committed one points at sibling path crates, which a CI runner will not have: **U5 must check what `Cargo.toml` the release tag will carry** (path deps would fail CI on all three systems).
- **Next:** U5 (spec §3.3 to §3.6), Sonnet.

### U5 (session 9, Sonnet, 2026-11-26), done

- Docs: `CHANGELOG.md` (`26.1.0-beta`, unreleased), `CODE_OF_CONDUCT.md`, `.github/pull_request_template.md`, `CONTRIBUTING.md` checked (commands match; points at the code of conduct). README: two neutral screenshots in `docs/screenshots/` (`main-dark.png`, `main-light.png`, taken from the release build on a scratch profile and a made-up sample folder, sidebar cropped out because it shows account and user names; sample folder deleted), a formats table with read/write status, the write-safety paragraph, Linux build packages, Beta wording. These README edits sit on top of Julian's own uncommitted README changes and are **not committed**.
- `tools/release/bump.ps1`: dry run clean; a real run on a scratch copy moved Cargo.toml, 6 lock entries and the changelog date. Refuses a bad version, a missing changelog section, or the same version.
- Export (`tools/release/export.ps1` into the scratchpad): 889 files, 29 MB, scan all zero, no `.claude`/`shots`/`graphify-out`, no file over 5 MB. `denylist.txt` needed no change. The atlas crates resolve from crates.io, so the Cargo.toml question from U4 is settled: the export strips the path keys, CI gets crates.io versions.
- Checklist for Julian: `x7-progress/lane-r.md`.
- Not checked: `cargo check` inside the export (CI will); light/dark README shots show a "1 selected" row in an indexing X: drive (fine). macOS only in CI.
- No Disk Atlas left running; real settings untouched (scratch APPDATA).
- **Next:** U6 (final checks), Sonnet: fmt, clippy, `cargo test --workspace`, release build, dark and light shots, `hand-check.md` items 1 to 3 added.

### U6 (session 10, Sonnet, 2026-11-26), done

- `cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean; `cargo test --workspace` all pass (1168 app, 611 lib, the rest small, 0 failed); `cargo build --release -p disk-atlas` built.
- Dark and light shots of the release build on a scratch profile: `shots/x7/u6-main-night.png`, `u6-main-day.png` (both look right). Real settings untouched. No Disk Atlas left running.
- `hand-check.md` has items 1 to 4 for Julian. Not checked here: the skip, Details and backdrop by eye on Julian's own files; macOS (CI only).
- **Next:** Julian's hand check and the item 4 answers; then confirm, `bump.ps1 26.1.0-beta`, the release checklist.
