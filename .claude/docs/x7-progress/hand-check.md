# X7: what Julian checks by eye

Items 1 to 3 are added in U6.

## Item 4: video choppy, and tearing

File: `X:\Documents\Videos\Video tekmovanje konec 1.mp4`, from about 2:38 (the first 2:30 barely move).

1. **Choppiness.** Play it in Quick Look, windowed and then full screen (F). Motion should be even. Before X7 it stuttered about every half second; now full screen should be steady once the first second has passed, and windowed should show at most a rare hitch (about one in 15 pictures, the same or better than VLC on this PC).
2. **Tearing.** If the picture still splits into shifted horizontal bands, the bands are not in the picture Disk Atlas hands to Windows (measured: they happen at scan-out). Two questions, then a decision:
   - Does the same file tear windowed in another player (Films & TV or VLC)?
   - With G-SYNC set to "full screen only" once (NVIDIA Control Panel, Set up G-SYNC), does Disk Atlas still tear windowed?
   - **Decision for you:** if it tears only in Disk Atlas under G-SYNC windowed, the fix is inside GPUI (present with sync interval 1, or a waitable swap chain). That means a vendored, patched GPUI 0.2.2. Yes or no.
3. Switch G-SYNC back to how you had it.
