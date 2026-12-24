# Lane K: proof, power cuts, speed

**There already:** fuzz targets, outside checkers (fsck tools in WSL, `chkdsk`), tests that cut the write log at every point, `tools/conformance`, `tools/test-pipe`, the admin runner. **Missing:** random sequences of operations compared with a simple model, one command for everything, and comparisons with other tools.

| Unit | Work | Done when | Mark |
|---|---|---|---|
| K1 | **The test tool**, in `atlas-fs-core` behind a test-only feature, first used by `atlas-fat`. Random create, write, resize, rename, move, delete and attribute changes from a saved seed run on the writer and on an in-memory model. Then remount and compare names, contents and metadata. Use an established Rust property-testing crate for shrinking (check licence and age). | A bug planted on purpose is found and shrunk to a few steps. A failure prints one command that repeats it. | A |
| K2 | exFAT, UDF, HFS, HFS+ | Each runs 1,000 sequences without a difference, and the outside checker accepts a sample. Real bugs are fixed with a regression test. | |
| K3 | NTFS, APFS | As K2. | A |
| K4 | ext, XFS, Btrfs, F2FS | As K2. | A |
| K5 | The small writers, the encrypted volumes and the RAID and LVM layers, over one filesystem each | As K2, with fewer sequences where one run is slow. | |
| K6 | **One command, one report:** `tools/y6/check.ps1` runs builds, tests, K1's tool, outside checkers, power-cut tests and fuzzing in parallel where they do not disturb each other. Parts can be chosen. It writes JSON plus a short summary and cleans up. | A quick run and a full run work. A failure names format, seed, log and repeat command. | |
| K7 | **Benchmarks:** copying against robocopy, search against Everything, opening folders against Yazi, all against Windows Explorer, plus idle memory and background writes. Same data, several runs, median and spread. | `performance.md` has a table with date and version. A later run flags anything that got clearly worse. | |
| K8 | **Power-cut table.** For each writer: what an interruption can destroy, what the format protects, what the app can add. | `docs/power-cuts.md`, each cell backed by a test or marked as unknown. | A |
| K9 | **Close the gaps.** Formats without a journal write in a safe order. A record on the PC lets an interrupted change be finished or undone when the same disk returns, inside a write the user confirms. | The cut tests show old data intact at every cut point, or K8 states the remaining risk. | A |
| K10 | **Test pipe and Y5's unverified list.** Add what the pipe cannot do yet: paste, row menus, a password field, entering an archive, a second window, the storage page. Debug builds only, never the real cursor. Then sort Y5's `unverified` items: script it, `hand-check.md`, or not worth it (with the reason). | Each new command has a smoke test. Every item of the list has one of the three outcomes. | |

Do K10 right after K1. Do K7 right after K1 if lane X is waiting for it.

Where a kernel or a native tool is the judge, use its output only. The clean-room rule of Y4 stays.

## Lane T: the Qwen tester

Local model. Works from the main checkout, changes no source file and makes no branch. Runs only while no lane is building. Brief: `tools/lanes-next/tester-brief.md`.

| Unit | Work |
|---|---|
| T1 | Run `check.ps1` with new seeds. For each failure: repeat it, shrink it, and write a report with exact steps, expected result, real result and the log. Suggest missing cases. |
| T2 | Drive the app through the test pipe: section 5 of the spec, eject and resume on test images. Same report format. |

A finding goes to the manager with its repeat command. It counts only when the command fails again. "Looks correct" from the model is never a result.
