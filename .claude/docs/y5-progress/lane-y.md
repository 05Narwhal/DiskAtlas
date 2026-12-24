# Lane Y progress (Y6 lane E, units EJ1 to EJ6; branch `y6-e-eject`, worktree `.worktrees/y5-y`)

### EJ1, session 1 (2026-12-24): NOT FINISHED, stopped by the account limit

A fresh session continues EJ1 here. The worktree and branch exist: do not create them again.

**Advisor:** the approach call (unit is marked A) is done; do not repeat it. Its plan, followed here:
read each folder's security descriptor in the service and `AccessCheck` it against the pipe
client's token (identification level, so no app change and no `WIRE_VERSION` bump); filter
snapshot and changes; bound messages and time; write-restricted token; live test through the admin
runner. Call the advisor once more before the final commit (service and `unsafe` code).

**Finding (tell the manager; not fixed in any release):** the service as released in 26.1.0-beta
(installer, "For everyone") sends every name on every fixed drive to any signed-in user.

**Written and committed, never compiled or tested:**
- `lib`: `ipc::read_frame_capped`, `wire::MAX_REQUEST_PAYLOAD`, `record::REASON_SECURITY_CHANGE`, `UsnTree::folders`.
- `index-service`: new `access.rs` (visibility rules), `winacl.rs` (descriptors, client token, `AccessCheck`, privilege);
  `state.rs`, `session.rs` (filtering, tombstones, `ERR_NEED_SNAPSHOT` when a folder enters or leaves sight),
  `engine.rs` (descriptors loaded before publishing), `pipe.rs` (identity, hello/idle/write deadlines,
  service SID ACE, 8 clients), `install.rs` (SID type Restricted, two privileges, log folder DACL),
  `logfile.rs`, `service.rs`, `main.rs`, `examples/probe.rs`. Tests are in those files.

**Next, in order:**
1. `cargo test -p disk-atlas-index-service` and `cargo test -p disk-atlas-lib usn` (the first build of this
   worktree is slow: run it in the background). Then clippy for both with `-D warnings`, `cargo fmt --all`.
2. Write `tools/y5/ej1-service-live.ps1`, copy it to `X:\disk-atlas-testing\y5-y\`, run it with `ask.ps1 -Kind admin`.
   It must: stop if a `DiskAtlasIndex` service already exists; copy release `disk-atlas-index.exe` and the
   `probe` example to `%ProgramFiles%\DiskAtlas-y5y-test`; create a temporary local user (random password,
   group `S-1-5-32-545`; leave the `Testing` account alone); note whether `%ProgramData%\DiskAtlas` existed;
   `install`; show `sc qsidtype` and `sc qprivs`; wait for the "indexed" log lines; build a tree on X:
   (`public\everyone.txt`, `private\secret-name.txt` and `private\sub\deeper-name.txt` with access for
   Julian, SYSTEM and Administrators only, `later\before.txt`); run `probe --root <tree> X` as this account
   (rebuild the tree afterwards) and `probe --user <name> --root <tree> X` (password in `PROBE_PASSWORD`),
   then `probe --user <name> C` for the leak scan and the timing on C:; copy the service log into the result;
   in `finally`: uninstall, remove the user, the program folder, the tree and `%ProgramData%\DiskAtlas` if new.
   No prompts, a timeout on every wait.
3. Speed: record the descriptor load time (in the service log) and the snapshot time for C:.
4. `graphify update .`, advisor call, commit, finish this entry (a `## EJ1` heading only then: the supervisor
   reads such a heading as "unit done"), hand off `NEXT: EJ2`.
5. Ask the manager (`-Category scope`) whether the permission fix should also go into the release after Y5.

(Session 1's open items: replaced by session 2's block below.)

### EJ1, session 2 (2026-12-24): NOT FINISHED, account limit again

**Do not add a `## EJ1` heading until the rerun below is clean.** Advisor: both calls of this unit
are used; do not call again unless the held-handle check fails and its fix gets complicated.

**Done and committed.** Everything session 1 wrote compiles; tests, clippy and fmt passed
(commits `9f94fb67`, `63a7bc15`, and the one with this entry: see its message for what ran on the
last changes). `Cargo.lock` stays uncommitted: `dev` already has the same line
(`git checkout -- Cargo.lock` before rebasing).

**First live run** (admin job for `e1224100024db5`, the OLD loader, one descriptor per folder):
restricted SID type and the two privileges set, service runs, log written; 10 malformed messages
handled; elevated account all checks ok on X: (665,650 folders listed, 0 refused); limited user ok
on X: (5,699,876 entries, snapshot 13.9 s, 610,449 folders listed, 0 refused). Its C: probe was
still running (single-threaded, 900 s limit: a `TIMEOUT` there is no leak, only `refused` is).
**It was far too slow:** descriptors took 59.5 s on X: (674k folders) and 330 s on C: (2.03M), ready
after 524 s; service working set 1.66 GB (mostly the tree, as before this unit).

**Changed since that run, not yet run live** (advisor's review included):
- one descriptor per NTFS security id (`FSCTL_GET_NTFS_FILE_RECORD`, `usn::record::folder_security_id`,
  the id read again after the descriptor), and one journal catch-up before a volume is served;
- a deletion whose folder is gone too is now sent (as a nameless tombstone);
- a second permission change while a handle is open writes no journal record: such folders are read
  again every poll, and a change found that way changes `position_id` so clients take a new snapshot;
- bounds: 2 GiB budget for all buffered replies, 256 MiB for a volume's distinct descriptors;
- probe: listing check on 8 threads, holds `later` open across two ACL changes; the script installs a
  second time over the running service.

**Next, in order:**
1. `git status`; then `cargo test -j 4 -p disk-atlas-index-service`, `cargo test -j 4 -p disk-atlas-lib usn`,
   `cargo clippy -j 4 -p disk-atlas-lib -p disk-atlas-index-service --all-targets --all-features -- -D warnings`,
   `cargo fmt --all` (the PC runs low on memory: keep `-j 4`, foreground).
2. `cargo build -j 4 --release -p disk-atlas-index-service --bin disk-atlas-index --example probe`; copy
   `target\release\disk-atlas-index.exe` and `target\release\examples\probe.exe` to
   `X:\disk-atlas-testing\y5-y\bin\`, and `tools\y5\ej1-service-live.ps1` to `X:\disk-atlas-testing\y5-y\`
   (the copies there are from before the last changes).
3. When `ej1-live.log` ends with `failed steps:` (first job over; no `DiskAtlasIndex` service left), queue
   `ask.ps1 -Kind admin -Script X:\disk-atlas-testing\y5-y\ej1-service-live.ps1`.
4. The rerun must show: a non-zero "security ids" count and a much shorter permission time in the log;
   all probes ok, including `later` with the held handle; the second install ok; the limited user's X:
   numbers close to the first run's (5.70M entries, 610k folders: the probe catches leaks, not
   over-hiding); the C: snapshot time (the app gives up after 30 s without data).
5. `graphify update .`, commit, write the `## EJ1` entry with the measured times, delete
   `X:\disk-atlas-testing\y5-y\bin`, `HANDOFF EJ2` (the manager adds the unit). Question
   `e1224100505cd9` (put the fix into RL1?) is waiting for Julian; do not ask again.

**Seen, not fixed:** enumeration of C: took about 190 s in the first run (other builds were running);
a folder moved from a hidden place into sight makes clients that cannot list it take a whole new
snapshot; a folder held open since before the service started, its permissions changed before and
again after, is read again only at its last close.

**Open (unit not finished):**
- unverified: the security-id loader, the held-handle re-read and the second install against the running service -> EJ1
- unverified: a limited account on C: with no refused folder -> EJ1
- unverified: the app using the filtered service, end to end -> Z
- missing: the released 26.1.0-beta service shows every name to any signed-in user -> RL1 (Julian's call)

### EJ1, session 3 (2026-12-24)

- The first live run ended with one failed check: a limited account on C: was sent names from
  `C:\ProgramData\Microsoft\NetFramework\BreadcrumbStore`, which grants Everyone the list right
  without `SYNCHRONIZE`; `FindFirstFile` refuses that. Fixed in `fbe62667` (both rights required).
- Steps 1 and 2 above are done on that commit (24 service tests, 10 usn tests, clippy, fmt, release
  build, staged). The rerun is queued as `e122410442324a`. Then steps 4 and 5.

**Julian, 2026-12-24 (`e1224100505cd9`): the permission fix goes into RL1.** For RL1:
- It reaches RL1 through `dev`: EJ1 rebases and fast-forwards `dev` after the clean live rerun, so RL1
  branches after that. Do not take the branch before: the live run already found one leak.
- Regression tests: `cargo test -p disk-atlas-index-service` (the real-pipe test and the access-check
  test) and, installed for real, `tools/y5/ej1-service-live.ps1` through the admin runner.
- An update applies it: the installer uninstalls the registered service and installs the new one
  (`crates/installer/src/job.rs`, `install_with`); not tried from a real 26.1.0-beta install.
- Release notes: a security line. Until a "For everyone" install is updated, any signed-in user of
  that PC can get every file name on its fixed NTFS drives.

## EJ1 (2026-12-24): the index service shows each client only names it may list

**Was.** The service as released in 26.1.0-beta ("For everyone" install) sends every name on every
fixed NTFS drive to any signed-in user of the PC.

**Now** (branch `y6-e-eject`, `crates/index-service` and small `lib` additions; no app or wire change).
- A client gets an entry's name only when its own token may list and synchronize that folder and every
  folder above it. An unreadable descriptor hides the folder. A folder leaving or entering sight asks
  for a new snapshot; a deletion or move out of sight is sent without a name.
- The pipe takes interactive local users only, 8 at once, with size limits and hello, idle and write
  deadlines. The service runs with a restricted service SID and two privileges.
- One descriptor is read per NTFS security id. Folders whose permission change is still open, also
  one made before the service started, are read again on every poll.

**Tested.** 25 service tests, the `lib` usn tests, clippy, fmt. Live through the admin runner
(`tools/y5/ej1-service-live.ps1`, log `X:\disk-atlas-testing\y5-y\ej1-live.log`, 0 failed steps): an
elevated and a temporary limited account, malformed messages, permission changes with a handle held,
a reinstall over the running service, and a folder held across it. The limited account on C: 643,867
folders listed, 0 refused.

**Measured** (that log and the second run's, this PC, C: 6.49M entries, X: 6.3M).
- Reading permissions: 59.5 s on X: and 330 s on C: with one descriptor per folder; now 1.5 to 13.8 s
  and 18 to 32 s, the higher X: and C: figures with the journal read included (not timed alone).
- Service start to both drives ready: 524 s before, 149 to 159 s now (C: enumeration is 127 s of it).
- Snapshot: 4.0 to 5.1 s for the limited account. Service working set 1.6 GB.

**Review.** The advisor saw the approach and the service code. The two fixes the live runs led to
(`fbe62667`, `b1c5a7db`) came after and were reviewed by their tests alone.

**Limits, by design.** A folder moved from a hidden place into sight makes clients that cannot list it
take a new snapshot.

**Open.**
- unverified: the app using the filtered service, end to end -> Z
- unverified: updating a real 26.1.0-beta "For everyone" install applies the new service settings -> RL1
- missing: the fix in a release; until then 26.1.0-beta shows every name to any signed-in user -> RL1

## EJ2 (2026-12-24): install once, the service starts with Windows, uninstall removes it

Most of the row existed (one UAC prompt, auto-start service, uninstall, scan fallback). Built on
`y6-e-eject`; the manager allowed lane I's `index_service.rs` and `index_store.rs` (`e122412211330e`).

**Fixed.**
- The app asked the service only when it built an index, and a stopped service left a frozen index:
  the drive now goes back to the app's watcher. Rollback removes the service, a just-me uninstall
  leaves it, silent uninstall for everyone needs elevation, logs are removed, installer text corrected.
- Uninstall left the Hop firewall rule and install did not make it (PowerShell NetSecurity past 30 s
  with the service reading): now `HNetCfg.FwPolicy2`, 120 s, removed after the service stops.
- **Julian (`e12241420445b0`): keep the app's own scan, no later switch.** A service index holds names
  only: sizes and dates are unknown (not 0), it never replaces a walked index, and a size or date search
  or sort makes the app walk that drive (`IndexStore::need_sizes`).
- A second drive gave up on the service after 5 s: `Volumes` waits for the drive locks a snapshot walk
  holds. It now gets the 30 s stream timeout; `Hello` keeps 5 s.

**Done-when, on a scratch setup** (admin job `20261224-150327-789`, installed as SYSTEM to
`%ProgramFiles%\DiskAtlas-y5y-test`, 0 failed steps; app side cloaked debug build, scratch profile):
install and reinstall; auto-start, sign-in entry is `--background` only, no admin request, no task;
both drives built from the service (C: 6.36M entries, X: 5.70M), name search 638 results in 12 ms; sort
by size walked X: in about 155 s; service stopped: X: back on the watcher after 117 s, caught up after
599 s, a file made meanwhile found; service stop and start; uninstall leaves no service, process,
folder, registry entry, PATH change, firewall rule or ProgramData. Service working set 1.1 to 1.6 GB.
Tests: `-p disk-atlas -- index` 43, `-- index search` 105, lib `usn` 10, installer 15, clippy, fmt.
Scripts and logs: `tools/y5/ej2-install-live.ps1`, `X:\disk-atlas-testing\y5-y\ej2\`.

**Open.**
- missing: the index service sends no file sizes or dates, so a drive it serves shows none, after a relaunch too, until a size or date search makes the app walk it -> Julian e12241420445b0
- missing: the catch-up after a service stop relists every folder (612,489 folders, 478 s on X:, a walk takes about 155 s; name search works meanwhile); a walk beside the old index would fix it, IX5 proposed as the refresh-path unit -> IX5
- unverified: a real Windows restart with the service installed (only the start type was checked) -> Z
- unverified: updating a real 26.1.0-beta install -> RL1
- unverified: a size or date filter on a service-built drive in the running app (unit test only, live used the sort), and blank size cells on screen (columns hidden at that width) -> Z
- unverified: why the uninstall took about 4.5 min in the live run against 30 s in the diagnosis (the PC was loaded) -> Z
- unverified: the service's Volumes reply waiting behind a snapshot walk longer than 30 s (several clients, slow PC) -> Z
- unverified: clippy, the installer tests and the live run were not repeated after the rebase on dev (the index and search tests and a check of installer and service were) -> Z

```
NEXT: EJ3
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## EJ3 (2026-12-24): ejecting lets go of everything Disk Atlas holds on the disk

Row E3 of `y6/lane-e.md`.

- Eject parks the tabs on the disk at Home, takes its drive letters, folders and volumes off the lists (indexes, size walks and watchers stop), closes images and archives opened from files on it, Quick Look and Properties, then locks the letters and ejects. A refusal puts the sources and tabs back. When the disk goes its tabs close; a background window with nothing else closes, the window in use keeps a tab at Home (`app/src/state/sources/eject.rs`, `app/src/app/tabs.rs`).
- A transfer or a write on the disk refuses before anything is closed. Two disks can be on their way at once.
- The index service skips drives that can be ejected or unplugged (the system drive is always indexed).
- A fixed disk without administrator rights cannot be locked, so Plug and Play decides (it refuses while a file is open). The disk Windows runs from is never asked without the lock.
- Decided by the manager and Julian: background window closes, the window in use goes Home; the service skips removable and USB drives.
- Advisor once, before the commit: two bugs found and fixed (a second eject overwrote the first one's parked tabs; the list's `Changed` made a parked tab look moved on).
- Checks: engine device tests 77, index service 1, app sources, navigation, tabs, transfers, properties and window tests 202, then the window test again after the fixes; clippy `-D warnings` on the three crates; fmt.
- Live, on a test VHD (`tools/y5/ej3-vhd.ps1`, `ej3-live.ps1`, with an uncommitted test switch), scratch profile:
  - The index service started after the drive was attached logged "D: skipped (the disk can be ejected or unplugged)".
  - A tab set on D: parked at Home and D: left the sidebar; a refused eject brought all three tabs back (dark and light screenshots).
  - Open handles on D: (`handle64`, elevated run): the test app held one before the eject and none while ejecting. The two left were Julian's running Disk Atlas and another lane's test build, so the eject was rightly refused.
  - Windows refuses to eject a virtual disk's device node at all (veto 8, illegal device request), so the last Plug and Play step cannot be shown on a VHD.
- Rebased on `dev` after lane L: the eject also refuses while another volume keeps its journal on the disk, and takes the disk's snapshot sources with it; clippy and 206 focused app tests again (the live run was before the rebase).

**Open.**
- unverified: a real USB stick and USB disk ejecting to the end (the Plug and Play step), elevated and not -> Z
- unverified: the success path live (tabs closing, "can be removed safely"): other programs held the test drive; the window test covers the tabs -> Z
- missing: a tab on a volume Windows gives no letter (Mac formats) comes back at Home, not where it was, when Plug and Play refuses after the lock -> EJ4
- missing: a refused eject names nobody when the other program holds only folders (Restart Manager sees files) -> EJ4
- missing: no Eject is offered for attached VHDs and non-USB external enclosures; the index service skips them anyway, and hot-plug internal drives too -> EJ4
