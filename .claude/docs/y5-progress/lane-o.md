# Lane O (Y6 lane B in Y5's run), branch `y6-b-bugs`, worktree `.worktrees/y5-o`

## BG1 (row B1 of `.claude/docs/y6/lane-b.md`): DONE 2026-12-24

Branch `y6-b-bugs`, worktree `.worktrees/y5-o`. Gates: fmt, clippy (app, all targets and features) clean;
`cargo test -p disk-atlas --features test-driver` 1643 passed, 28 ignored (before the last test-only
commit; the 78 keymap tests pass with it).

**Causes.** (a) no shared key handler for text fields, and Quick Look's panel keys took typed letters.
(b) the hit-test canvas sat below its row (fixed with `top_0().left_0()`), and a text line (19 to 21 px)
was taller than its row (18 px Quick Look, 15 px side pane), so the top pixels of a line picked the one
above. (c) the side pane listened for copy and select all, but no key was bound there (new context
`DetailsText`).

**Checked in a cloaked instance.** Side pane: double click, drag, Ctrl+C, Ctrl+A. Quick Look: the line
under the pointer at 100, 125 and 150 %, also scrolled by part of a row; long lines are cut, not wrapped,
in both views. Dark and light screenshots.

**Text fields, copy / cut / paste / select all.**
- Driven live: rename, main search, path, command palette, settings search, log find, byte view Find and
  Go to, Properties comment, compress name and password (paste works; copy and cut leave the clipboard
  alone), side pane (copy, select all), Quick Look (copy). Byte view Find also takes `space k m i p s 0 - = + . ,`.
- Keymap test only (`every_field_keeps_the_clipboard_keys`, contexts not driven): permissions account,
  sidebar rename, settings label / hex / hop / EFS, PDF Find and password, archive password, unlock sheet.
  The picker's field has no context of its own and was neither driven nor listed in the test.
- The bar above the list (Julian, `e12241105376cd`): the Select-by-pattern bar is now a text field
  (`NameSelect` context; copy, cut, paste, select all driven live). The Filter bar stays as it was:
  Ctrl+A/C/X/V act on the files (also checked live).

**Test pipe notes.** A drag cannot be sent: the hidden window gets a buttonless move right after the press
(drag mapping was checked with a temporary build that ignored it). Changing `dpi` back mid-run skews later
clicks: use a fresh instance. The pipe's `properties` command showed the volume with a file selected;
Alt+Enter shows the file, so this is the pipe, not the app. A test script that owns the clipboard stalls the app's copy for 5 s.
Drive script: `X:\disk-atlas-testing\profiles\y5-o-drive.ps1`. `Cargo.lock` has one uncommitted `md-5`
line from the sibling repo, not from BG1.

**Flaky test seen (not from BG1, file untouched here).** `state::sources::tests::a_volume_of_an_unfinished_format_read_through_windows_takes_the_hosts_format_name` failed in one full run of three: tests calling `swapped_to_windows("Data", one mount)` share one temp folder, and each removes it when done (`sources.rs:5625`). The other two full runs: 1642 passed, 28 ignored.

**Merged into `dev` 2026-12-24** (rebased, fast-forward). Conflicts with lane K in the test pipe were kept both ways;
its `password` request now types into the archive and unlock fields, which are `RenameEdit` since this unit.
Gates on the merged code: clippy (app) clean, 1652 app tests passed, 29 ignored.

**Open.**
- missing: a real mouse drag in Quick Look and in the side preview (the pipe cannot send one) -> Julian's check list
- missing: live clipboard check of the permissions account, sidebar rename, settings label / hex / hop / EFS, PDF Find and password, archive password and unlock sheet (keymap test only) -> tester lane T
- missing: clipboard check of the file picker field (neither driven nor in the keymap test) -> tester lane T
- missing: the flaky `state::sources` test above (shared temp folder, not from BG1) -> manager

## BG2 (row B2 of `.claude/docs/y6/lane-b.md`): DONE 2026-12-24

**(a) Recycle Bin stays empty.** Not reproduced as "empty for ever": the old build listed the 37 items
of the day. Probable cause, measured on 3,039 items (3,000 one-byte files from C: and X:, debug build):
the view drew nothing and "0 items" until the whole listing ended, which took 2.9 s for the list plus
13.7 s of shell size lookups (16.6 s); a disk event during that time threw the result away and started
again. Now sizes come from the `$R` file (2.7 s in all; same sizes as the shell on the 37), a listing in
flight is kept and run once more (`recycle::HostListing`, unit test), and the view says "Reading the
Recycle Bin…". The app showed 3,039, as Windows did, with an HFS+ volume open beside it.

**(b) `.jar` icon.** List view was already right (Y5 S3, `f627b69b`). In the icon view Java's picture was
about two thirds of its neighbours: a type icon smaller than asked is now enlarged, at most 3 times
(`fill_edge`). Looked at dark and light: 7z bat dll docx exe html iso jar json mp3 mp4 msi pdf py
torrent ttf txt xlsx zip.

**(c) Copy as path** quotes files, folders, the breadcrumb and the open folder; "Copy path in quotes" is
gone. A quoted path pasted into the path field still opens (it already trimmed quotes). The Mac path
form is unquoted.

Gates: fmt, clippy (app, all targets and features), `cargo test -p disk-atlas --features test-driver`.

**Open.**
- unverified: "Copy as path" pasted from a running window (the pipe refuses the menu pick; only `quoted_path` is unit-tested) -> tester lane T
- unverified: a disk event arriving while the bin is still being read, in the app (`open_image` leaves the bin view; only `HostListing` is unit-tested) -> tester lane T
- missing: `.url` files (Steam and web shortcuts) show a blank page icon in the icon view -> manager (BG7 or new)
- missing: one bin item Windows cannot describe fails the whole host listing with an error (`trash` 5.3 `list`) -> manager
- missing: with the bin open, the sidebar also keeps the last folder highlighted and the status bar keeps its counts -> manager
- missing: `state::hfs_writer::tests::big_jobs_on_an_apfs_volume_commit_once_not_per_item` failed once in a full run after the rebase (line 3496), passed 3 times alone and in the next full run; file untouched here -> manager

## BG4 (row B4 of `.claude/docs/y6/lane-b.md`): IN PROGRESS 2026-12-24 (account limit; no code changed yet)

**Decided.** Julian (`e122415180412b`): fall back to X25519 with old versions. Manager: new-to-new must
negotiate the hybrid (preferred on both sides; a test asserts the negotiated group); test old/new in both
directions with each side as client; pairing and identity checks the same on both paths; UI and docs never
call a fallback transfer post-quantum; the policy in one place so refusing classical later is a one-line change.

**Found.** Hop = `atlas-hop` (main `b36e342`), rustls 0.23.46 + `ring` (no PQ group), all in `tls.rs::provider()`
and three `Cargo.toml` feature lists. 26.1.0-beta has no Hop; RL1's 26.2.0-beta ships it classical only, and RL1
is not held for BG4. DESIGN.md's dependency table says Julian kept `ring` "for now" (2026-12-15; the aws-lc-rs
switch then passed the suite); the Y6 plan is newer. With no common group rustls answers alert 40, which
`session.rs` shows as `NotPaired`.

**Approach (advisor).** rustls `aws_lc_rs` provider (AWS-LC: ISC/Apache-2.0/MIT/BSD, GPL-compatible; C build,
prebuilt NASM on Windows, this PC has no NASM); `kx_groups = [X25519MLKEM768, X25519]` set explicitly in
`provider()`; `ALPN` and `PROTOCOL_VERSION` unchanged. quinn and rustls features to aws-lc-rs; move rcgen only if
that drops `ring` from the app (`cargo tree -i ring`, `-i rustls -e features`).

**State.** Worktree `Libraries\Rust\atlas-hop-y5o` (branch `y5-o`), unchanged. Baseline with `ring` in
`X:\disk-atlas-testing\y5-o\bg4\` (target dir `target\`): build the release examples, copy `hop_peer.exe` to
`hop_peer_ring.exe`, make `old-state\identity` with `hop_peer_ring pair --state old-state --to 127.0.0.1:1
--bind 127.0.0.1:0`, run `quic_raw 4 8` three times. It was started but not seen to finish: check, rerun if missing.

**Next.** Ring-made identity bytes into a test (same fingerprint, handshake) before the switch; switch; tests
(negotiated group asserted; X25519-only peer both directions; old `hop_peer_ring` against new both ways,
pairing included); `quic_raw` after; WSL build of `atlas-hop`; DESIGN/README/`tls.rs`/`Cargo.toml` comments, app
CHANGELOG, THIRD-PARTY, `Cargo.lock`; advisor before committing the crypto; fast-forward `atlas-hop` `main` and
commit the app lock back to back. Then the carried items below.

**Open.**
- missing: BG4 itself (only reading and the decision are done) -> BG4
- unverified: macOS build of `atlas-hop` with aws-lc-rs -> Z
- unverified: "Copy as path" pasted from a running window (from BG2; K10's pipe paste may cover it) -> BG4
- unverified: a disk event arriving while the bin is still being read, in the app (from BG2) -> BG4
- missing: `.url` files show a blank page icon in the icon view (from BG2) -> BG4, else BG7
- missing: one bin item Windows cannot describe fails the whole host listing (`trash` 5.3 `list`, from BG2) -> BG4, else manager
- missing: with the bin open, the sidebar keeps the last folder highlighted and the status bar keeps its counts (from BG2) -> BG4, else manager
- missing: flaky `state::hfs_writer::tests::big_jobs_on_an_apfs_volume_commit_once_not_per_item` (from BG2) -> manager
