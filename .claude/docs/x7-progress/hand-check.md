# X7: what Julian checks by eye

Open a video in Quick Look (a long-named one helps for item 2). Release build, from `cargo run --release -p disk-atlas` or `target/release/disk-atlas.exe`.

## Item 1: the skip chevrons

Press Right and Left in a playing video, then several times fast. Three chevrons, no circle or disc, light up one after another in the skip direction with a small travel; "10 s" under them adds up on repeated presses; the run restarts without a jump and fades about half a second after the last press. Readable on a bright picture too (soft shadow). With Settings > motion = reduced: chevrons appear together, no travel.

## Item 2: Details text inside the panel

Quick Look > Details tab, with a long file name (for example "Pegasus 3 2026 1080p Chinese WEB-DL H264 AAC-PegasusReleaseGroupWithAVeryLongName.mp4"), in full screen and in the smallest window; and Properties (Alt+Enter) on the same file. Every value wraps inside the panel, nothing is cut at the right edge; labels stay on one line. Seen but not fixed (spec "Changes during build"): three other places clip long text without an ellipsis.

## Item 3: the bottom edge of full screen

Press F on a video (and F11 on the main window). The bottom pixel row must be black, not your wallpaper; Alt+Tab and Win+D leave no black window behind; Esc and Ctrl+W leave none either. Also look whether the NVIDIA overlay shows a notice (not tested here), and a second monitor if you have one.

## Item 4: video choppy, and tearing

File: `X:\Documents\Videos\Video tekmovanje konec 1.mp4`, from about 2:38 (the first 2:30 barely move).

1. **Choppiness.** Play it in Quick Look, windowed and then full screen (F). Motion should be even. Before X7 it stuttered about every half second; now full screen should be steady once the first second has passed, and windowed should show at most a rare hitch (about one in 15 pictures, the same or better than VLC on this PC).
2. **Tearing.** If the picture still splits into shifted horizontal bands, the bands are not in the picture Disk Atlas hands to Windows (measured: they happen at scan-out). Two questions, then a decision:
   - Does the same file tear windowed in another player (Films & TV or VLC)?
   - With G-SYNC set to "full screen only" once (NVIDIA Control Panel, Set up G-SYNC), does Disk Atlas still tear windowed?
   - **Decision for you:** if it tears only in Disk Atlas under G-SYNC windowed, the fix is inside GPUI (present with sync interval 1, or a waitable swap chain). That means a vendored, patched GPUI 0.2.2. Yes or no.
3. Switch G-SYNC back to how you had it.

## Then

Confirm, and the bump to v26.1.0-beta (`tools/release/bump.ps1 26.1.0-beta`) and the release checklist (`lane-r.md`) follow.
