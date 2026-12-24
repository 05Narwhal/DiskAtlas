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

### EJ1, session 2 (2026-12-24): NOT FINISHED, account limit again

**Do not add a `## EJ1` heading until the rerun below is clean.** Advisor: both calls of this unit
are used; do not call again unless the held-handle check fails and its fix gets complicated.

**Done and committed.** Everything session 1 wrote compiles; tests, clippy and fmt passed
(commits `9f94fb67`, `63a7bc15`, and the one with this entry: see its message for whether the last
changes were tested). `Cargo.lock` stays uncommitted: `dev` already has the same line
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
