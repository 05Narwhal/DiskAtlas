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

## BG4 (row B4 of `.claude/docs/y6/lane-b.md`): DONE 2026-12-24

**Built.** Hop agrees on the hybrid `X25519MLKEM768`; a copy from before falls back to `X25519` (Julian,
`e122415180412b`), which is not post-quantum. rustls provider `aws-lc-rs` instead of `ring` (ISC, Apache-2.0,
MIT, BSD: GPL-compatible; a C build, prebuilt NASM objects on Windows). The policy is `KX_GROUPS` in
`atlas-hop` `tls.rs`: refusing classical later is deleting one line (and a clearer message, `DESIGN.md`).
ALPN and protocol version unchanged; pairing and pinning are the same on both paths. `ring` stays for `rcgen`
(gpui and `idevice` keep it in the app anyway). `atlas-hop` `main` `e69419d`; app lock gains `aws-lc-rs`,
`aws-lc-sys`.

**Shown.** The group is asserted by an in-memory rustls QUIC handshake through the real client and server
configs (new-new hybrid; `X25519`-only peer in both directions; both pins and the exporter checked). quinn
reports the group only behind a test feature of its own. The real `ring` build's `hop_peer` against the new
one: pairing (same codes) and a send, both directions, bytes identical. An identity made with `ring` keeps
its fingerprint (test). Raw QUIC 8 streams on loopback: `ring` 155-190 MB/s, new 166-181, no difference
beyond noise. Linux (WSL): builds, tests pass but the race below. `idevice` installs its default provider
before both places it needs one.

**Carried items.** Bin open: no folder highlighted, footer blank (dark and light shots). Seen in the app: the
row of the folder behind the bin did nothing (navigating to the folder shown is ignored); sidebar rows now
leave the bin. `.url`: blank page when `IconFile` is gone (5 of 8 shortcuts on this desktop); the type's icon
now, checked in the icon view, on the guarded shell pool. Shots in `X:\disk-atlas-testing\y5-o\bg4-shots\`.

**Merged into `dev` 2026-12-24** (rebased, no conflicts, fast-forward).

**Open.**
- unverified: macOS build of `atlas-hop` with `aws-lc-rs` -> Z
- missing: `atlas-hop` needs a new version before it is next published (26.2.0-a goes out classical; manager `e12241709466c8`); RL1's merge of its release branch touches `Cargo.toml` next to these lines -> Z
- missing: rebasing `release-26.2.0-beta` onto `dev` must drop the Hop lines of CHANGELOG and THIRD-PARTY and regenerate the lock (manager `e12241738440b6`, passed to lane N) -> RL1
- unverified: "Copy as path" pasted from a running window (the clipboard held a file copy I would not overwrite; `quoted_path` is unit-tested) -> T
- unverified: a disk event arriving while the bin is still being read, in the app -> T
- missing: one bin item Windows cannot describe fails the whole listing (`trash` 5.3 `list`): needs our own enumerator for `recycle.rs`, `undo.rs`, `host_job.rs`, `com_thread.rs`; skipped items must be counted and said, or Empty leaves them silently -> manager
- missing: with the bin open the storage bar, breadcrumb and preview pane still describe the folder; breadcrumb, path field and the pipe's `open` of the folder shown do not leave the bin either -> manager
- missing: Linux: `atlas-hop` `damaged_state_is_never_trusted` races (the whole file has arrived, correct, before the cut); fails on the old `main` too -> manager
- missing: flaky `state::hfs_writer::tests::big_jobs_on_an_apfs_volume_commit_once_not_per_item` (from BG2) -> manager
- unverified: Julian's real Recycle Bin holds 64 items, the visible ones `a.txt` from under AppData made 16:24-16:32 today, probably a lane's test; not touched (manager told) -> manager

```
NEXT: BG6
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## BG6 (row B6 of `.claude/docs/y6/lane-b.md`): DONE 2026-12-24

**Comparison and steps:** `.claude/docs/y6/signing.md`. Recommendation: SignPath Foundation (free), else Certum
(EUR 49 a year). The question `e1224181143cde` was skipped (Julian away; manager), so the choice is open.
Nothing bought or applied for.

**Fixed on the way.** A signature is appended to the file, so `payload.rs`, which read the trailer from the last
16 bytes, would have found no payload in a signed setup exe. It now skips the PE certificate table and its
padding; the `uninstall.exe` copy no longer points at a signature it does not carry.

**Shown.** Unit tests (all padding lengths, hostile headers). A debug `setup.exe` signed with a throwaway
in-memory certificate (`Set-AuthenticodeSignature`, no store changed): payload listed and read, the copy
`NotSigned`. Gates: fmt, clippy (installer, all targets and features), `cargo test -p disk-atlas-installer`.
Merged into `dev` (fast-forward).

**Open.**
- missing: Julian's choice of signing option (recommended: SignPath Foundation; Certum if refused); after it, steps 1 to 7 of `signing.md` -> manager (for Julian)
- unverified: `gh` listed no GitHub release for `05Narwhal/DiskAtlas` on 2026-12-24 although tag `v26.1.0-beta` exists; SignPath needs a published one -> manager
- unverified: macOS build of `atlas-hop` with `aws-lc-rs` -> Z
- missing: `atlas-hop` needs a new version before it is next published (manager `e12241709466c8`); RL1's merge touches `Cargo.toml` next to these lines -> Z
- missing: rebasing `release-26.2.0-beta` onto `dev` must drop the Hop lines of CHANGELOG and THIRD-PARTY and regenerate the lock (manager `e12241738440b6`) -> RL1
- unverified: "Copy as path" pasted from a running window (only `quoted_path` is unit-tested) -> T
- unverified: a disk event arriving while the bin is still being read, in the app -> T
- missing: one bin item Windows cannot describe fails the whole listing (`trash` 5.3 `list`): needs our own enumerator for `recycle.rs`, `undo.rs`, `host_job.rs`, `com_thread.rs`; skipped items counted and said -> manager
- missing: with the bin open the storage bar, breadcrumb and preview pane still describe the folder; breadcrumb, path field and the pipe's `open` of the folder shown do not leave the bin either -> manager
- missing: Linux: `atlas-hop` `damaged_state_is_never_trusted` races; fails on the old `main` too -> manager
- missing: flaky `state::hfs_writer::tests::big_jobs_on_an_apfs_volume_commit_once_not_per_item` (from BG2) -> manager
- unverified: Julian's real Recycle Bin holds 64 items (probably a lane's test), not touched -> manager

```
NEXT: BG5
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## BG5 (row B5 of `.claude/docs/y6/lane-b.md`): DONE 2026-12-24, not deployed

The website, `Websites\Vite\disk-atlas-website`: branch `y6-b-website` from its `main`, worktree
`Websites\Vite\disk-atlas-website-y6b` (its `node_modules` junction is removed). Not merged, not pushed
(manager: deploys wait for Julian). Screenshots, traces and the two scripts: `X:\disk-atlas-testing\y5-o\bg5\`.

**(a) "Every format, one window" cut off (`599e770`).** Reproduced on `main`: the long lead left the pinned
one-screen scene too little room, so window and ring ran off the bottom at phone, landscape, laptop and full-HD
sizes. The section may now be taller than the screen and pins by its bottom edge; window and ring size from the
screen height; the copy is wider from `md` up; the page snap rests on the section's top too. On screens too short
for both, the copy scrolls up before the ring turns. Checked at nine sizes from 360x640 to 2560x1330.

**(b) Phone scrolling (`7952ce9`).** Measured first. The formats ring (45 chips and 45 hidden hover pins in 3D)
was re-layered on every frame of a scroll anywhere on the page. It is now composited only near its section, and
touch screens drop the pins. Phone viewport, CPU x4, desktop GPU, medians of 3, before -> after, ms per frame:
formats 24.6 -> 19.2, platter 39.3 -> 26.1, closing section 26.7 -> 18.6 (layers there 111 -> 55).
`yarn build`, lint and 217 tests pass.

**Open.**
- missing: deploy the cut-off fix now or with 26.2.0? Skipped, not decided (`e12241851329bd`). Recommended: now; `main` (live) has the cut-off and the two commits do not depend on the release -> Julian
- missing: `release-26.2.0` of the website and `y6-b-website` both start from `main`; whichever ships second needs a rebase (`graphify update .` too, not run on `y6-b-website`) -> manager
- unverified: scrolling on a real phone; the numbers are emulated -> Julian
- missing: Julian's choice of signing option (recommended: SignPath Foundation; Certum if refused); after it, steps 1 to 7 of `signing.md` -> manager (for Julian)
- unverified: `gh` still lists no GitHub release for `05Narwhal/DiskAtlas`; SignPath needs a published one -> manager
- unverified: macOS build of `atlas-hop` with `aws-lc-rs` -> Z
- missing: `atlas-hop` needs a new version before it is next published (manager `e12241709466c8`); RL1's merge touches `Cargo.toml` next to these lines -> Z
- missing: rebasing `release-26.2.0-beta` onto `dev` must drop the Hop lines of CHANGELOG and THIRD-PARTY and regenerate the lock (manager `e12241738440b6`) -> RL1
- unverified: "Copy as path" pasted from a running window (only `quoted_path` is unit-tested) -> T
- unverified: a disk event arriving while the bin is still being read, in the app -> T
- missing: one bin item Windows cannot describe fails the whole listing (`trash` 5.3 `list`): needs our own enumerator for `recycle.rs`, `undo.rs`, `host_job.rs`, `com_thread.rs`; skipped items counted and said -> manager
- missing: with the bin open the storage bar, breadcrumb and preview pane still describe the folder; breadcrumb, path field and the pipe's `open` of the folder shown do not leave the bin either -> manager
- missing: Linux: `atlas-hop` `damaged_state_is_never_trusted` races; fails on the old `main` too -> manager
- missing: flaky `state::hfs_writer::tests::big_jobs_on_an_apfs_volume_commit_once_not_per_item` (from BG2) -> manager
- unverified: Julian's real Recycle Bin holds 64 items (probably a lane's test), not touched -> manager
- missing: BG3 moved to Y6's new setup (manager); BG7 and BG8 were waiting on it -> manager

Lane O is done.
