# X5. Libraries, release, Quick Look and system fixes: the 2026-11-24 list

Written by the Opus lead on 2026-11-24 from Julian's list after testing X4 (22 items, 5 screenshots), with his answers to twelve questions. This is the spec. The work plan (lanes, sessions, hand-off rules, start prompts) is `.claude/docs/x5-lanes.md`. Read only the sections your unit names, and always §0.

**Intent.** Disk Atlas goes public: a free, open-source GitHub release (Windows downloads, no updater), and its format engines published on crates.io as standalone `atlas-*` libraries others can use. Before that, the bugs Julian hit in X4 get fixed (Win+E also opening Start, indexing that never starts, Ctrl+C no longer stopping a dev run, stuck hover, GLB thumbnails), Quick Look video becomes a player with the habits of a good one (autoplay, frame stepping, cursor hiding, a volume curve that feels linear, subtitles everywhere and customizable), and iPhone photos become findable.

**Non-goals.** macOS and Linux downloads (CI only compile-checks them). Code signing (unsigned, explained in the README). An in-app updater (Julian: none). iPhone albums or the Photos database (Julian: "I just want to see the files"). Extracting ext (wrapper around `ext4-view`), the archive readers (wrappers around existing crates), the iPhone code (GPL, from Lumen), USN, search, sizes or anything in `crates/app`. Publishing to crates.io or pushing to GitHub: Julian does both himself.

**Anti-goals.** A public commit that names Claude, carries a co-author trailer, or contains `.claude/`, `shots/`, memory files, local paths or Julian's email. A library that panics on hostile bytes (rule 2 travels with the code). A change that breaks the app's imports for the other lanes while the libraries move. Win+E opening a window **and** Start. Over-testing in parallel lanes (Julian: tests burn his usage). **Every UI item is accepted only from a screenshot of the running build doing the thing.**

## 0. Rules for every item

1. X4 §0 rules 1 to 3 hold (X3 rules, *R* items find the cause first and write it in "Changes during build", lean testing).
2. **Leaner than X4** (Julian): no workspace test run in any lane. A unit runs `cargo check` and `cargo clippy -p <crate it touched> -- -D warnings`, plus only the tests it adds or the module tests of the code it changed (`cargo test -p <crate> <filter>`). New parsers get hostile-input tests; nothing else gets new tests unless the logic is real and non-visual. The final merge session runs the full checks once.
3. Screenshots: one dark screenshot per visible change; light and dark only in the final session.

Item numbers are Julian's list in order: 1 libraries to crates.io, 2 storage bar animation while indexing *R*, 3 iPhone sizes and photos, 4 3D thumbnails that never generate, 5 Details panel in fullscreen, 6 clicking the fullscreen top bar pauses, 7 Win+E also opens Start *R*, 8 a default Meta+key shortcut, 9 subtitle settings, 10 MKV files that do not play *R*, 11 hide the cursor with the controls, 12 skip animation, 13 `.` and `,` frame stepping, 14 autoplay, 15 Ctrl+zoom anchor, 16 subtitles in MP4 and other containers, 17 volume curve, 18 black fill in fullscreen *R*, 19 hover that stays on, 20 indexing that does not start and C: without storage parts, 21 Ctrl+C on a dev run *R*, 22 GitHub release.

Screenshots (Julian's images #10 to #14): #10 item 2 (grey used part, hatched rest, no categories), #11 item 4 (GLB rows with no thumbnail: ardor_gaming…, computer_case, epic, gaming_computer…), #12 item 5 (solid panel over the right of the video, controls cut off under it), #13 item 18 (letterbox bands in the theme's dark blue, not black), #14 item 19 (the window close button stays red after the pointer left).

## 1. Decisions

| # | Decision | Why |
|---|---|---|
| Y1 | **Libraries: `atlas-*` crates, `MIT OR Apache-2.0`**, each its own folder and git repo under `X:\Documents\Coding\Projects\Libraries\Rust\atlas-<name>`, version 0.1.0. Crates: `atlas-core` (block reading, the error type, the filesystem trait and the model types it uses), `atlas-partition` (GPT, MBR, APM), `atlas-dmg` (UDIF and its plist), `atlas-sparsebundle` (sparse image and sparse bundle), `atlas-dc42`, `atlas-vhd` (VHD and VHDX), `atlas-vmdk`, `atlas-vdi`, `atlas-bitlocker`, `atlas-luks`, `atlas-hfs`, `atlas-hfsplus`, `atlas-apfs`, `atlas-ntfs`, `atlas-exfat`, `atlas-fat`, `atlas-btrfs`, `atlas-xfs`, `atlas-iso9660`, `atlas-udf`. Writers move with their readers. | Julian chose the licence and prefix. The licence is his call as sole author (K1 confirms every moved file carries only his header). |
| Y2 | **Disk Atlas uses them as `{ version = "0.1", path = "X:/Documents/Coding/Projects/Libraries/Rust/atlas-<name>" }`** (absolute path, so every worktree builds). `disk-atlas-lib` re-exports each crate at its old module path (`pub use atlas_ntfs as ntfs;` in `fs/mod.rs`, `atlas_core` items at `io`, `fs`, `error`), so `crates/app` and the other lanes see no change. The public repo export (Y12) drops the `path` keys. Julian publishes in dependency order (core first); the release waits for that. | Julian: "publish first, then crates.io deps". |
| Y3 | **Publish-ready means**: full `Cargo.toml` metadata (description, `repository = "https://github.com/05Narwhal/atlas-<name>"`, keywords, categories, `readme`, `rust-version`), README with a usage example, LICENSE-MIT and LICENSE-APACHE, CHANGELOG, crate rustdoc with a doctest that compiles, `#![forbid(unsafe_code)]` where the crate has none, fixtures over 1 MB excluded from the package, `cargo publish --dry-run` clean, tests and fuzz targets moved with the crate. | crates.io and docs.rs norms. |
| Y4 | **Win+E opens one Disk Atlas window and nothing else.** The hook swallows E; Windows then sees a lone Win press and release and opens Start. Find the cause first; the expected fix is the one PowerToys uses: before the Win key-up passes, inject an unassigned virtual key (e.g. `0xE8`) so Windows no longer reads it as a lone Win tap. Win+E stays optional and off by default. | Item 7, Julian: "It didnt before". |
| Y5 | **Default global shortcut: Win+Shift+E** (macOS Cmd+Shift+E, Linux Super+Shift+E), always on, opens a new window, the same as Win+E. It fills the existing `system.global_shortcut` setting (no default today) and stays rebindable. Windows: the existing `RegisterHotKey` path. macOS and Linux (X11): the `global-hotkey` crate (MIT/Apache, Tauri, maintained) if it passes rule 7; on Wayland, Settings says global shortcuts are not available. If registration fails, Settings › Keyboard says "In use by another app". | Item 8, Julian: Win+E exists only on Windows. |
| Y6 | **Ctrl+C stops a dev run** (`cargo run -p disk-atlas`) again, the whole process, resident part included. Find what took it away (the resident or background mode detaching from the console, or a console control handler) and restore it for runs attached to a console. A release launch stays detached. | Item 21. |
| Y7 | **Indexing always starts and ends with the storage parts.** Find why a volume sometimes never starts, and why C: finished indexing with no categories on its bar. Every attached volume reaches "indexed" and its category sizes (Video, Photos, Apps, …) after one start, a resume from cache, or a volume arriving later. | Item 20. |
| Y8 | **Storage bar while indexing**: coloured category segments grow from the left as sizes arrive and ease (300 ms) into their widths; the part of "used" not yet counted carries a soft light sweep (theme accent, low alpha, 1.6 s loop); no hatching; the label reads "Indexing… 43 %"; when done, the sweep fades out. Reduced motion: no sweep, segments jump. | Item 2 *R* (W17 sweep and percentage never seen), Julian chose this. |
| Y9 | **iPhone**: the two volumes are named "Internal Storage" and "Apps" (as Windows names them); the device gets a "Photos" entry that opens `/DCIM`; folder sizes work over AFC (background, capped, cancellable, like host folder sizes); a locked or untrusted phone shows "Unlock your iPhone and tap Trust" instead of an empty DCIM. Photos copy out with the normal copy and drag. | Item 3, Julian: "view my photos in the file explorer normally like in Windows". |
| Y10 | **Quick Look video habits**: video and audio always play on open; in fullscreen the cursor hides when the controls hide and returns on the W11 real move; ← → skip 5 s with a centred glass badge ("⟲ 5" / "5 ⟳", 600 ms fade, repeats stack "10", "15"); `.` steps one frame forward, `,` one back, pausing first and showing the frame number briefly; volume is a perceptual curve: slider position *p* in 0..1 maps to gain = 10^(60·(p−1)/20) (60 dB range, *p* = 0 is mute), so equal slider moves sound like equal loudness steps (as Apple does); stored as the slider position. | Items 11 to 14, 17. |
| Y11 | **Fullscreen Quick Look**: everything outside the content is pure black `#000` (item 18 *R*); clicks on the top bar, its buttons and the Details panel never reach the video (item 6); Details is a glass overlay (the top bar's frosted glass, 12 px radius, inset 12 px from the edges, 360 px wide, slides in from the right in 200 ms) floating over a full-size video, with the bottom controls full width above it in z-order (item 5). Ctrl+wheel and pinch zoom anchor at the pointer in image, video and PDF (item 15). | Julian chose the glass overlay. |
| Y12 | **GitHub release**: a fresh public repo built by `tools/release/export.ps1`, which copies the tree without `.claude/`, `shots/`, `graphify-out/`, `.worktrees/`, local `path` deps and any file the denylist names, scans the result for Julian's email, `X:\`, `C:\Users`, "Claude" and "Co-Authored-By", and commits as Julian (his `user.name` and `user.email` from git config, no trailer). The repo has README (what it does, screenshots, the SmartScreen "More info › Run anyway" note, build steps), LICENSE (GPL-3.0-or-later), THIRD-PARTY notices (ffmpeg and every bundled binary with its licence), CONTRIBUTING, SECURITY, issue templates, and GitHub Actions: on a `v*` tag, build the Windows installer, attach it with SHA-256 checksums; on every push, `cargo check` on Windows, macOS and Linux. No updater (K4 confirms none exists and removes any update check). | Julian: fresh repo, simple commits, only him as author; Windows only; unsigned. |
| Y13 | **Subtitles**: text tracks in any container ffmpeg reads (MP4/MOV `mov_text`, M4V, WebM WebVTT, AVI with sidecars, TS) use the X4 W13 path. Settings › Quick Look › Subtitles: size (5 steps), text colour, background (none, shadow, box with opacity), outline width, font (system UI or the theme's), vertical position, "Override ASS styles" (off), with a live preview line. | Items 9, 16. |

## 2. Lane S: system

### 2.1 Win+E, Win+Shift+E, Ctrl+C (items 7 *R*, 8, 21 *R*). Unit S1.
Y4, Y5, Y6. The hook change is `unsafe` Win32 and is reviewed in the same session. Check with a real keyboard is Julian's (injected keys are skipped by the hook, X4 hand-check 1); write the steps into the progress file. Files: `platform/resident.rs`, `platform/global_shortcut.rs`, `lifecycle.rs`, `main.rs`, settings Keyboard page.

### 2.2 Indexing that does not start; C: without storage parts (item 20 *R*). Unit S2.
Y7. Reproduce from a cold start, a warm start from cache and a volume plugged in late; trace each volume's state machine and find the stall (likely a lost wake-up, a cache entry marked done without category sizes, or a volume skipped while another indexes). Fix and leave one test for the found case. Publish per-volume progress and category sizes in the form lane L's bar reads (ask from L1).

### 2.3 iPhone (item 3). Unit S3.
Y9. `platform/ios.rs`, `state/sources.rs`, sidebar. sonnet-builder builds from this section; the lead reviews against rule 2 (AFC values are hostile).

## 3. Lane P: Quick Look

### 3.1 MKV, subtitles everywhere, subtitle settings (items 10 *R*, 16, 9). Unit P1.
Cause first: a haiku-runner runs `ffprobe` over every `.mkv` on `X:\` (script in the scratchpad, output a table of container, video codec, profile, pixel format, audio codec, subtitle codecs, and whether our player opened it) and reports only the distinct combinations and the failures. Pegasus 3 ("Movies to watch") is one known failure. Fix every failing combination ffmpeg can decode. Then Y13.

### 3.2 Playback habits (items 14, 11, 12, 13, 17, 6). Unit P2.
Y10, and the item 6 part of Y11.

### 3.3 Fullscreen look and zoom (items 5, 18 *R*, 15). Unit P3.
Y11. Item 18: find why the fill is the theme colour despite W10.

## 4. Lane L: storage bar, hover, 3D thumbnails

### 4.1 Storage bar and stuck hover (items 2 *R*, 19). Unit L1.
Y8: first find why the X4 sweep and percentage never showed. Item 19: the window's caption buttons (and any hover) can keep the hover look after a fast exit; find the cause (a missed leave event when the pointer leaves the window, or hover state kept in our own flag instead of GPUI's hover), fix it at the root so every hover benefits, and check close, maximize, minimize, sidebar rows and list rows.

### 4.2 3D thumbnails (item 4). Unit L2.
Cause first, with the files in Julian's screenshot if found on his disks (search the index for `custom_gaming_pc_fbx_file.glb`), else Sketchfab-style GLBs: Draco or meshopt compression, KHR texture transforms, embedded JPEG/PNG/KTX2/WebP textures, sparse accessors, 32-bit indices, node transforms, files over a cap. Draco/meshopt: show the generic 3D icon with the reason in Details, unless a maintained pure-Rust decoder passes rule 7. Parser changes follow rule 2.

## 5. Lane K: libraries, then release

### 5.1 Core and the pattern (item 1). Unit K1 (Opus).
Check every Y1 name on crates.io first; if any is taken, stop and ask Julian. Design `atlas-core` from what `crate::io`, `crate::fs` and `crate::error` give the format modules today (keep the API, drop app-only items). Extract `atlas-core` and `atlas-hfsplus` per Y2 and Y3, re-export, and get the app building with no change in `crates/app`. Write the step-by-step recipe in `x5-progress/lane-k.md` for K2 and K3.

### 5.2 The rest (item 1). Units K2 (filesystems), K3 (images, partitions, crypt).
Follow the recipe. haiku-runner does the moves, headers and metadata; the lead fixes the build and reviews. Fuzz targets and seeds move with each crate.

### 5.3 Release (item 22). Unit K4.
Y12. Writes the publish order for Julian (`cargo login`, then `cargo publish -p` in dependency order) into the hand-check. Runs the export into a scratch folder, not GitHub, and lists what the scan found.

## 6. Final session

As X4's: full fmt, clippy `-D warnings` and `cargo test --workspace` once; light and dark of every changed screen; the 22 items walked in the running build; `x5-progress/hand-check.md` for Julian (real-keyboard Win+E and Win+Shift+E, an iPhone, the MKV folder, the publish order, the export output to push).

## Changes during build

(Each lane records causes found, small decisions and deviations here, with the unit id.)

- S1 (2026-11-24), item 7 *R*, cause: X2/X3 caught Win+E with Explorer's own registry redirect, so Explorer handled the key and Start never saw a lone Win. X4 S1 moved it into the `WH_KEYBOARD_LL` hook, which swallows E and injects the mask key (`0xE8`) from inside the hook at E's key-down; Windows still read the Win release as a lone tap (Julian: Start opens). Not reproducible here (the hook skips injected keys, so only a real keyboard shows it). Fix as Y4: after a hook chord fires, the hook swallows the real Win key-up and injects mask down, mask up and the Win key-up in one `SendInput`, so the order is fixed and the release Windows sees is never lone. Hand-check for Julian.
- S1, item 21 *R*, cause: since X3 S2 (`fe0917e`, 2026-11-18) debug builds are GUI-subsystem too (Y10), so a dev run has no console and never gets Ctrl+C, while `cargo run` ignores Ctrl+C itself and waits for its child. Fix: debug builds join the parent's console at start (when there is one) and install a console control handler that flushes settings and exits; release builds never do.
- S1, Y5 deviation: on Windows the default Win+Shift+E goes through the same hook as Win+E (every chord with the Windows key does since X4), not `RegisterHotKey`, so it gets the same Start masking; `RegisterHotKey` stays the path for chords without Win, and "In use by another app" shows for those. The global shortcut now opens a new window (was: bring forward). "Clear" became "Reset" (back to Win+Shift+E): the shortcut is always on.
- S1, Y5 not done: the macOS and Linux (X11) registration through `global-hotkey`. It cannot be compiled or run from this Windows machine (GPUI's macOS and Linux builds need their own toolchains), so it waits for a session with CI or a Mac/Linux box; the non-Windows Settings row still shows the command to bind. Recorded in `x5-progress/lane-s.md`.
- K1: `atlas-core` is taken on crates.io; the core crate is **`atlas-fs-core`** (Julian, 2026-11-24). Read every `atlas-core` in Y1 to Y3 as `atlas-fs-core`. Core also carries `io::file::FileSource` (every image reader needs it). Format internals other formats use (`atlas-hfsplus`'s B-tree, decmpfs, Unicode) are public modules; test fixtures cross crates through a `test-util` feature. Details and the recipe: `x5-progress/lane-k.md`.
- **P1, item 10 *R* (cause, 2026-11-24):** not the files. `ffprobe` 9.1 reads all 85 `.mkv` on `X:\` without error (13 codec combinations; Pegasus 3 is plain HEVC Main 1920x804 + AAC). The player's own decode command gives frames from Pegasus 3 with ffmpeg 9.1 (at 0 s and 3000 s) and none with the 2013 `N-55702` build that sits first on Julian's PATH (Python's Scripts folder): `Unable to parse option value "-1" as pixel format`, which is "no decoder for this codec". That build decodes H.264 and fails HEVC, VP9 and AV1 (checked on one file of each). A dev run has no current ffmpeg to find (the installer bundles 9.1 beside the exe; `locate()` looked only in `DISK_ATLAS_FFMPEG_DIR`, the exe's folder and PATH), so it fell back to the 2013 one. Fix: `locate()` also looks in `%LOCALAPPDATA%\DiskAtlas\ffmpeg` and the usual install places (WinGet Gyan/BtbN packages, `Program Files\ffmpeg`, `C:\ffmpeg`, Chocolatey, Scoop), and the failure notice names the outdated build and how to get a current one.
- P2: the skip badge uses ⟲ ⟳ as written; they render. Frame stepping is a seek of one frame period (the player has no decode-one-frame mode); the chip shows the 1-based picture number.
