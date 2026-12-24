# Lane X: transfers

**Julian's decision:** after an interruption, show the unfinished transfer with **Resume** and **Discard**. Never resume without being asked.

| Unit | Work | Done when | Mark |
|---|---|---|---|
| X1 | **Transfer record.** For each running job: source, target, options, finished files, and for the current file the size, time stamp and the last position known to be on disk. Small, checked when read, and safe if the app dies while writing it. | Killing the app at random points always leaves a record that is correct or behind, never ahead of what is on disk. | A |
| X2 | **Mid-file pause and resume** for copies between normal drives. The partial file keeps a temporary name until it is complete. | Pause at 40 % of a 10 GB file, resume, and the hashes match. No finished part is copied again. | |
| X3 | **The same for copies to and from disks and images that Disk Atlas opens itself.** Where a format cannot keep a partial file safely, say so in the window and restart that one file. | Each writer either resumes inside the file or is listed as "restarts this file". | A |
| X4 | **After a crash, power cut or unplugged disk:** the unfinished transfer appears when the app starts or the same disk returns (recognised by its volume id, not its letter). Before resuming, check that the source is unchanged and compare the end of the copied part. | Resume, Discard, changed source, missing source and wrong disk each show a clear message (screenshots). Discard removes only the partial file. | A |
| X5 | **Transfer window:** "Eject when done" for removable targets, using E's eject. The window is wide enough that its status line stays on one line. | The longest real status text fits without wrapping. A failed eject is reported, not hidden. | |
| X6 | **Speed.** Measure copy, move, delete and create against K7's benchmarks and fix the largest gap first: small files, one large file, same drive, different drives. | Before and after numbers. The remaining gaps are listed with their reason. | |

A move deletes the source only after the target is written and checked. That rule is never traded for speed.

If E4 is not on `dev` when X5 starts, do X6 first.
