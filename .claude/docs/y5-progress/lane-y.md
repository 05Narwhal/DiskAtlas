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

### EJ2, session 1 (2026-12-24): NOT FINISHED, account limit

**Do not add a `## EJ2` heading until the live rerun is clean.** Advisor: the approach call (moment 1)
is done; do not repeat it. Manager decision `e122412211330e`: lane Y may edit
`state/index_service.rs` and `index_store.rs` (lane I's files).

**Found.** Most of the row existed (one UAC prompt, auto-start service, uninstall, scan fallback).
Gaps: the app asked the service only at start, when after a Windows start it is still reading the
drives, so it was never used; a stopped service left a frozen index; a restarted one ended it for
the run; installer text still said it serves names the reader may not open.

**Done, commit `2ecdabdb`** (compiles; installer 15, index-service 29, app index 17 tests pass; fmt).
App: `await_service`/`take_over` in `index_store.rs`, `gone`/`retry_after` and `ERR_NO_VOLUME` in
`index_service.rs`. Installer: rollback removes the service, just-me uninstall leaves it, silent
uninstall for everyone needs elevation, service logs removed, text corrected (shots
`X:\disk-atlas-testing\y5-y\ej2\inst-options-{night,day}.png`, both fine).

**Live run** (`tools/y5/ej2-install-live.ps1`, job `20261224-134334-521`, log
`X:\disk-atlas-testing\y5-y\ej2\ej2-live.log`): install and reinstall over the running service all
ok (auto-start, restricted SID, sign-in entry is `--background` only, no admin request, no task);
uninstall left nothing **except the Hop firewall rule**. The service was ready about 220 s after its
start (X: 31 s, C: 195 s). The stop/start phase was released unused, and the app never got that far:
the debug app's own scan of C: ran over 10 minutes.

**Next, in order:**
1. Done: the leftover rule was removed (admin job `20261224-140050-475`, 0 left).
2. Fix why uninstall leaves the rule (manager asked). `job.rs` `uninstall()` calls
   `run_firewall(.., false)` and the install-time removal works; the cause is not known. Silent mode
   drops the `Done` note (`main.rs` `run_plain`): print it, then the rerun names the failure.
   Suspects: `--undo-integrations` of the debug app running into the 30 s bound just before it
   (the uninstall took about 40 s), or the removal failing or timing out as SYSTEM.
3. `cargo clippy -j 4 -p disk-atlas-installer -p disk-atlas-index-service -p disk-atlas --all-targets --all-features -- -D warnings` (not run).
4. Rerun live. App trace to see, in order: "built from the index service", "switched to the index
   service", after go-stop "back to the watcher", after go-start "switched" again. A drive the
   service already has is built from it at once if it is searched while C: scans
   (test pipe `search` in a folder on X:). Raise `-PhaseSeconds`, or the C: scan outlasts the job.
   Test app: exe in `ej2\app\`, `APPDATA`/`LOCALAPPDATA` under `profiles\y5-y`, settings
   `general.resident = false` and `system.global_shortcut = ctrl-alt-shift-f11` (the default
   Win+Shift+E hooks the keyboard over Julian's running app), `DISK_ATLAS_INSTANCE=y5-y`,
   `DISK_ATLAS_TEST_CLOAK=1`, `DISK_ATLAS_TRACE_INDEX=1`; wait a few seconds after stopping one
   before starting the next. Rebuild it with
   `--config profile.dev.package.disk-atlas-lib.opt-level=3`; pack with `disk-atlas-pack` from a
   stage holding the app, helper and **release** service exe.
5. Check what search results on a service-built drive show as size: the index holds size 0 and no
   date for every file (`usn/tree.rs`), so size filters and columns may be wrong (existing since the
   service; not looked at yet).
6. `graphify update .`, `## EJ2` entry, delete `ej2\stage`, `ej2\app` and the setup exe, hand off.

A Disk Atlas of Julian's runs on the desktop (main checkout `target\release`): never run the
installer in the desktop session, it would ask that app to quit.

**Open (unit not finished):**
- missing: uninstall removes the Hop firewall rule -> EJ2
- unverified: the app switching to the service, falling back and switching again, live -> EJ2
- unverified: a real Windows restart with the service installed -> Z
- unverified: updating a real 26.1.0-beta install -> RL1

### EJ2, session 2 (2026-12-24): notes while working

**Firewall.** With the installer run as SYSTEM (`X:\disk-atlas-testing\y5-y\ej2\ej2-uninstall-diag.ps1`,
log `ej2-diag.log`) both the add on install and the removal on uninstall "did not finish in time"
(30 s). The cause is not isolated: a quiet-PC timing (`ej2-fw-timing.log`) shows PowerShell alone
4.7 s, the COM `HNetCfg.FwPolicy2` add 4.4 s, netsh 3 s, one NetSecurity query 4.3 s. In the failing
runs the index service was enumerating both drives, the full script ran, and stderr was piped unread.
Silent mode now prints the job's note (`main.rs`), so a diag sees it.

**Search on a service-built index** (to be confirmed by a test): `usn/tree.rs` gives every file size 0
and no date, so size and date filters and columns would be wrong, and `take_over` replaces a walked
index that has both.

**Firewall fixed** (`job.rs`): the rule is made and removed through `HNetCfg.FwPolicy2` with its own
120 s limit, and removed after the service has stopped. The diag, installer run as SYSTEM beside the
reading service: an old-style rule present before, 1 new rule after install, 0 after uninstall, no
firewall note (0 failed steps).

**Julian (`e12241420445b0`): keep the app's own scan, no later switch.** Manager: an index from the
service shows size and date as unknown, size and date filters and sorts must not be silently wrong, a
stopped service must not leave a frozen index. Done: `take_over`/`await_service` removed;
`IndexStore::sizeless` + `need_sizes` (the app walks that drive once a size or date search wants it);
`usn` scan gives no size instead of 0. So "switched to the index service" in step 4 above is obsolete.
- missing: the index service sends sizes and dates -> Z (Y6; not to be built now)
