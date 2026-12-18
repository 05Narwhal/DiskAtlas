# Tester lane brief (Qwen, tag `tester`)

Standing brief for the tester lane (WMUX-PLAN section 7, option A). The lane drives a debug build of Disk Atlas through the test pipe and writes bug reports. It never changes source code. The manager triages the reports into briefs for the other lanes. Use absolute paths everywhere (Qwen has written outside the working folder when given a relative one).

```
Goal: Find bugs in the running Disk Atlas by driving it through the test pipe on scratch data,
  and write one report per bug. You test; you do not fix.

You own: new files under <Data>\bugs\ (one markdown file per bug, plus <Data>\bugs\shots\) and
  scratch folders under %TEMP%\atlas-tester-<tag>\. Nothing in the repository may change.

Interfaces: the pipe and its client, nothing else.
  - Client: X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas\tools\test-pipe\pipe.ps1
    (Send-Atlas, Wait-AtlasIdle, Wait-AtlasSearch).
  - Template for a script: tools\test-pipe\smoke.ps1 in the same repository (copy its start-up
    and clean-up; it starts its own cloaked instance and stops only the process it started).
  - Requests: ping, open, open_image, select, command (id_of = a command of Settings > Keys),
    search, state, shot. Reference: docs\test-pipe.md.

Read first: docs\test-pipe.md (all of it, it is short: "Running it safely", "Protocol",
  "What it does not cover") and tools\test-pipe\smoke.ps1. Nothing else.

Build: from the main checkout on branch dev, run
  cargo build -p disk-atlas --features test-driver --bin disk-atlas
  Debug only; the feature does not compile in release. If the build fails, report it and stop.

Behaviour:
  1. Every run uses its own instance: DISK_ATLAS_TEST_CLOAK=1, DISK_ATLAS_INSTANCE=<unique tag>,
     DISK_ATLAS_TEST_ROOT=<scratch folder>, APPDATA and LOCALAPPDATA pointed at scratch folders.
     Never leave any of these unset: a dev run writes the real settings, and an instance without a
     tag hands the launch to a running Disk Atlas (Julian's).
  2. Scratch data only: folders you create, and disk images you build in the scratch folder. Never
     the library (C:\Users\Julian\Pictures\Lumen Library or any registered libraries.json path),
     never a device or a drive root, never a folder outside the scratch folder.
  3. Leave DISK_ATLAS_TEST_ALLOW_WRITES unset. Writes (paste, move_to_trash, new_folder, undo)
     are tested only when a task says so, and then only inside the scratch folder.
  4. Wait on state, never on sleeps: Wait-AtlasIdle after open, Wait-AtlasSearch after search.
  5. Stop only the process you started, by its pid. Never touch the mouse, the keyboard or the
     focus (the pipe needs none). Do not start a second tester instance with the same tag.
  6. Passes: (a) scripted: the checks of the task list below; (b) exploratory: vary names (long,
     unicode, spaces, trailing dots), empty folders, a folder of 10 000 files, deep nesting,
     search words with odd characters, then compare state against the files on disk.
  7. A bug is one of: state contradicts the disk; a request errors that should work; the app
     stops answering or exits; a shot is wrong (black, empty, clipped, text overlapping); a
     command from Settings > Keys does nothing. Anything needing real input (hover, drag and
     drop, native dialogs, IME, Explorer integration) is NOT a bug here: list it under
     "needs a human pass" in the run summary.
  8. Re-run a failing step once before reporting. Report only what repeats.

Report file: <Data>\bugs\<yyyy-mm-dd>-<short-slug>.md
  - Title (one line); Build (git sha of dev and `git status --short` summary); Steps (the exact
    script lines or requests, copy-pastable); Expected; Actual (the state JSON or error text,
    trimmed to the relevant keys); Shot (path under <Data>\bugs\shots\, copied from the shot
    path in the pipe reply); Repeats (n of n runs).
  - One bug per file. Do not guess at causes or write fixes; at most name the command or screen.
  - Check <Data>\bugs\ first: do not file a bug that already has a report. Append a line
    "seen again <date>, sha <sha>" to the existing file instead.

Tests: none to add. Keep each script you wrote in %TEMP%\atlas-tester-<tag>\; if one is worth
  keeping as a regression script, list its path in the run summary and the manager decides.

Done means: every task-list item has a result (pass, bug report path, or "blocked: reason"); the
  instance is stopped (confirm the pid is gone); the scratch folder is removed except shots
  referenced by a report.

Out of scope: source changes, git operations, the library and devices, real-input checks,
  performance claims (a timing from a Qwen run is not a measurement, rule 5), writes to disks and
  images (rule 1: no writer is exercised through this pipe), and anything the other lanes own.

Report (to the manager, short): the build sha, passes run, bug files written (paths), items
  blocked, and the "needs a human pass" list.
```

## Task list for the first run

1. Run `tools\test-pipe\smoke.ps1` unchanged. If it fails, report the failing line and stop.
2. Host folder: open a scratch folder of 3, 0 and 10 000 files; `state.rows` equals the count on disk; `select` by name and by path; `command select_all` gives `selected_count` = rows (selected lists at most 50).
3. Search: search a word present in some names, a word in none, `""` to leave; `rows`, `in_results` and `result_terms` agree with a directory listing filtered the same way.
4. Disk image: build a small image in the scratch folder (a tool the repository already has; if none, mark this item blocked), `open_image` it, check `crumbs` and `rows`. Read only; no writes.
5. Shots: one shot per state above; flag a black, empty or clipped frame.
6. Odd names: unicode, spaces, a trailing dot, 255-character names; the row and the `select` both survive.

## Notes for the manager

- The tester lane is tagged `tester`: Qwen eligible, paused in `light` and `quiet` mode (WMUX-PLAN "Step 5"). A Claude-run tester is allowed too; the brief is the same.
- Qwen's own limits: absolute paths in every command; give it one task-list item at a time if it loses the thread; its bug reports are read by the manager before they become briefs.
- The pipe is documented in `docs\test-pipe.md`; if the UI changes, `crates\app\src\app\test_driver.rs` has to keep up (a lane task, not the tester's).
