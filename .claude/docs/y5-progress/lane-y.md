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

**Open (unit not finished):**
- missing: compile, tests, clippy and fmt -> EJ1
- unverified: the restricted service starts, opens volumes, makes pipe instances and writes its log -> EJ1
- unverified: a limited account and malformed messages against the running service -> EJ1
- missing: the released 26.1.0-beta service shows every name to any signed-in user -> RL1 (Julian's call)
