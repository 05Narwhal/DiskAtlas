# Lane H progress (Hop)

## H0 (2026-12-15): `atlas-hop` skeleton, design note, parsers, fuzz target

**Done.** New crate `atlas-hop` 26.2.0-a (`MIT OR Apache-2.0`) in `Libraries\Rust\atlas-hop`, built in the sibling worktree `atlas-hop-y5h` (branch `y5-h`), fast-forwarded into its `main` (commit `7ae2471`). The app's `Cargo.toml` is untouched: nothing uses the crate until H3.

- `src/frame.rs`: frames `type u8 | len u32 | payload`, per-type caps checked before allocation; Hello, ManifestPage, ManifestEnd, Reply, Chunk, FileDone, Cancel with encode and parse.
- `src/manifest.rs`: paged manifest, `ManifestBuilder` (duplicates, file-as-parent in either order, `u64` overflow, totals, a 256 MiB path-memory cap), `check_chunk`, and `check_target(TargetPolicy)` which classifies (not rejects) names a receiver cannot hold: Windows device names, `<>"|?*`, trailing dot or space, UTF-16 length, case and normalisation collisions through `atlas-casefold`.
- `src/path.rs`: the hard wire-path check (`..`, `.`, empty and absolute, drive letters, `\`, `:`, control characters, dot-and-space names, caps 4,096 / 255 / 128).
- `DESIGN.md`: frame format, manifest, journal, pairing, mDNS, dependency table with licences, name policy.
- `fuzz/fuzz_targets/frames.rs` (frame streams into the parsers and builder), seeds from `tests/seeds.rs`.
- Library lints deny `indexing_slicing`, `arithmetic_side_effects`, `unwrap_used`, `expect_used`, `panic`; `unsafe` forbidden.

**Gates run:** `cargo fmt --check`, clippy `-D warnings` with `--all-targets --all-features` and with `--lib` and no features, `cargo test` (18 tests: one per hostile class, round trips, 50,000 files in pages, a 20 GB sparse file's chunk maths), `cargo check` of the fuzz crate. The fuzz target was run in WSL afterwards (see Open).

**Refinements to the plan (all in DESIGN.md, none reverse a decision):**
1. Chunk hashes travel with each chunk, not in the manifest (hashing every file before sending would read everything twice and delay the start; rule 11). The file hash is BLAKE3 over the ordered chunk hashes.
2. The manifest is paged, with an end frame of totals.
3. **Pairing is commit-reveal, not a bare 6-digit exporter digest.** The plan's version is grindable by a man in the middle (20 bits, retry the handshake about a million times). H2 builds the commit-reveal described in DESIGN.md (advisor review at commit, per the plan).
4. Names a receiver cannot hold are classified, not rejected; default action is rename, skip optional.

**Dependencies (recorded, not added):** `quinn` 0.11.12 and `rustls` 0.23 are already in the app's lock; crypto provider **`ring`** (Apache-2.0 AND ISC, already in the lock, GPL-compatible; `aws-lc-rs` is also compatible but a second C build); **`rcgen` replaces `ed25519-dalek`** (the identity key is the certificate key); `blake3` 1.8.7, `mdns-sd` 0.23.0 (Apache-2.0 OR MIT). The 18-month release check is for the session that adds each (H1, H2). `atlas-casefold` is the one dependency in use.

**Fuzz run:** target `frames` ran in WSL (Kali, nightly, cargo-fuzz 0.13.2) on 2026-12-15: 1,101,112 runs in 121 s from the generated seeds, no crash, no artifacts.

**Open.**
- missing: journal parser and its fuzz target, `Resume` frame (type 8 to 15), release-date check of each crate added -> H1
- missing: `PairCommit` and `PairReveal` frames (type 16 to 31) -> H2
- unverified: nothing pushed or published, by rule -> Z

```
NEXT: H1
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## H1 (2026-12-15): the transfer engine

**Done.** `atlas-hop` 26.2.0-a in `Libraries\Rust\atlas-hop`, fast-forwarded into its `main` (`bcf4621`; the app's `Cargo.toml` is still untouched, H3 wires it). Design details are in the crate's `DESIGN.md` ("Transfer engine and resume").

- **Engine.** `send::send` and `recv::receive` over a `quinn::Connection`; `net` (endpoints, transport settings), `tls` (identity, pinned mutual TLS), `plan` (deterministic sorted walk, symlinks skipped and listed), `names` (a name the disk cannot hold is renamed; an existing top-level name is never written into or over), `journal` (parser, fuzz target), `node::Node` (blocking front: `send`, `accept`, a `Transfer` with progress, cancel, wait). New frames `Resume` (8) and `Finished` (9). 4 chunk streams pulling (file, chunk) jobs from one queue, frames built in one buffer and handed to QUIC without a copy, bounded in-flight memory (32 chunks), receiver hashes every chunk itself.
- **Resume.** One journal and one `<n>.part` per large file in `.hop-<id>`; files of one chunk are written beside their final name as `.hop-<id>-<n>.part` and renamed. Claimed chunks are re-hashed from the part; one-chunk files claimed finished are always re-hashed. Cancel (close code 1) by either user deletes partial files and the journal, finished files stay; any other end is an interruption and resumes. One session per transfer (exclusive lock, a second one is told Busy).
- **Review fixes** (advisor, after my first version): panics and errors on detached blocking work reach the session; quiescence before cleanup; hostile mtimes (`i64::MAX`) no longer panic; the Hello fingerprint must match the TLS peer; **TLS session resumption is off** because a resumed session skips the certificate check (a flippable-policy test proved the hole, then the fix); rustls' own signature check is kept in the custom verifiers.
- **Tests (all pass, `cargo test`, 27 lib + 9 integration, plus the seed test):** round trip with empty folder, empty file and exact-chunk file; existing name never overwritten; decline leaves nothing; five random cuts of a 64 MiB tree with a **restarted sender** (journal still matches, resumed bytes equal on both sides); a pulled-cable UDP relay with 1 % loss and a 2 s idle timeout (both sides Connection errors, state kept, next session resumes); damaged state (a byte flipped in every chunk of the part, part truncated, journal byte flipped, journal deleted) never yields wrong bytes; receiver-side cancel with 400 small files (nothing half-done, no `.hop-` name left anywhere; every `same_tree` check now also fails on any leaked `.hop-` entry); pinning refuses an unlisted peer in both directions; forgotten peer cannot resume a TLS session; hostile resume frames; hostile mtimes.
- **Fuzz at Y4's bar** (WSL Kali, nightly, code of `f629399`; only TLS and docs changed after): `frames` 14,207,438 runs in 601 s and `journal` 9,324,157 runs in 601 s, no crash, no artifact.
- **Gates:** `cargo fmt --check`, clippy `-D warnings` with `--all-targets --all-features` and with `--lib` and no features, `cargo test`, `cargo package --list`.

**Measured** (all on this PC, loopback, release build, files on `X:`; none is a LAN number):
- 50,000 files, 159 MB (`ATLAS_HOP_SRC_TREE`, the same tree): whole transfer 53.5 s (935 files/s) including an 8.5 s walk; **`robocopy /E /MT:8` of the same tree to the same disk: 16.0 s**. Hop is about 3x slower here. The 5,000-file run is 3.6 s; the rate falls past about 35,000 files; not isolated. The first version took 71 s then 259 s: concurrent renames out of one shared folder cost NTFS about 5 ms each (`small_file_floor`: 16 threads plain write 131 us/file, write plus same-folder rename 204 us, from a shared folder 426 us), which is why one-chunk files live beside their final name.
- 20 GB (20,000,012,345 bytes) one file, sparse source, receiver writing to `X:`: 128.3 s, **156 MB/s**. No disk baseline was taken, so this is not a statement about the link.
- Dependencies, dates from the crates.io API: quinn 0.11.12 (2026-09-14), rustls 0.23.46 locked app-side (2026-10-14), rcgen 0.14.12 (2026-12-07), blake3 1.8.7 (2026-08-20), tokio 1.54.1 (2026-10-21), bytes 1.12.2 (2026-11-17), ring 0.17.14 (2025-03-11, past 18 months). **Provider decision (Julian, `e1215074022f61`): keep ring.** aws-lc-rs was built and the whole suite passed with it (3 feature lists plus `tls::provider()`, about 2 extra minutes of C build), so the switch is ready if he changes his mind.

**Open.**
- unverified: LAN throughput against iperf3 and robocopy to a share (90 % of the link target) -> H4
- missing: small-file speed, 935 files/s against robocopy's about 3,100 on the same disk, the rate falls past about 35,000 files, cause not isolated (walk time 8.5 s of the 53 s is part of it) -> H4
- missing: `PairCommit` and `PairReveal` frames, unpaired peers limited to pairing, the receive consent policy (`ReceiveOptions::new` accepts everything by default), `mdns-sd` release-date check -> H2
- missing: clean-up of interrupted transfers never resumed (`.hop-<id>` folders and `.hop-*.part` files beside them) and a discard action -> H3
- unverified: nothing pushed or published, by rule -> Z

```
NEXT: H2
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## H2 (2026-12-15): discovery, pairing, trust, the listener, the firewall script

**Done.** `atlas-hop` in `Libraries\Rust\atlas-hop`, commits `d15d437` and `316d32a` fast-forwarded into its `main` (the app's `Cargo.toml` is still untouched, H3 wires it). Details in the crate's `DESIGN.md` ("Pairing, trust and the listener", "Discovery").

- **Frames** `PairCommit` (16), `PairReveal` (17), `PairDone` (18, an H2 addition so trust is stored only when both users said yes), with caps and seeds.
- **Pairing** (`pair`): commit-reveal six-digit code over the TLS exporter (the grindable bare-exporter version of the plan is not used); the responder's user is asked before any commitment is sent; a global failure lock (three failures in 60 s lock pairing for the minute); one pairing at a time.
- **Trust** (`trust::TrustStore`): rename, forget, "always accept", atomic checksummed file, a damaged file is an error and never an empty store. `tls::Identity::load_or_create` keeps the identity in one atomic checksummed file.
- **Visibility** off / trusted only / everyone, as in the plan: off refuses all incoming (sending still works), trusted only announces no name and refuses unpaired devices in the handshake, everyone lets an unpaired device do one thing: pair. Every outgoing connection is pinned (`Expect::Device` or `Expect::Pairing`).
- **Listener** (`service::Service`): bounded routing stage; `Hello` only from a trusted fingerprint, checked before any state folder, lock or journal exists; **receive consent**: the callback re-reads the trust store on every offer, skips the question for "always accept", otherwise asks the UI (`ServiceUi::offer`), which may answer "accept always". `ReceiveOptions::new` now declines every offer (`accept_all()` for tests).
- **Discovery** (`discover`): mDNS `_hop._udp.local.`, TXT hostile-input parser, 256-device cap, undialable addresses dropped; the announcement is only a hint, every connection is pinned to the stored fingerprint. `mdns-sd` 0.23.0 released 2026-12-14 (crates.io API, 2026-12-15): inside the 18 months.
- **Firewall** (`tools/y5/hop-firewall.ps1`, app repo, commit `7e525b6`): inbound UDP rule per program (the QUIC port is chosen by the system and mDNS needs 5353), Private and Domain profiles only, group "Disk Atlas Hop", `Add` idempotent, `Remove` only touches rules of the group, `Status` needs no elevation. **Checked through the admin runner** on a test-named rule and a program path that does not exist: add, add again (still one rule), status, remove (none left), a relative path refused. Output: `X:\disk-atlas-testing\y5-h\hop-firewall-test.out.txt`.
- **Advisor** reviewed the crypto and trust code at commit; its fixes are in `316d32a` (receive started on accept only, shutdown never waits for a dialog, atomic identity file, reveal-order test).

**Gates:** `cargo fmt --check`, clippy `-D warnings` with `--all-targets --all-features` and with `--lib` and no features, `cargo test` (44 lib, 7 service, 9 transfer, seeds; the 3 ignored are the big benchmarks and the seed writer). Fuzz (WSL Kali, nightly): target `frames`, now with the pairing frames, 8,143,044 runs in 301 s from the generated seeds, no crash, no artifact (lean bar; the 10-minute runs of H1 covered the unchanged parsers).

**Follow-up the same day (Julian: "fix the items now"):**
- **Installer** (`crates/installer/src/job.rs`): an all-users (elevated) install makes the Hop rule for the installed `disk-atlas.exe` (progress line "Allowing Hop through the firewall"), the same rule as `hop-firewall.ps1` (group "Disk Atlas Hop", Private and Domain, per program); an elevated uninstall removes it before the files go. The program path reaches PowerShell through an environment variable, never inside the command text. A failure is a note, not a failed install. A just-me install is not elevated and makes no rule; Windows asks on first listen (recorded below). One unit test (script text); the command runner is the existing bounded runner of the service step, now shared.
- **`atlas-hop` `interrupted`**: `list(dest)` and `discard(dest, id)` for transfers never resumed (the state folder, its lock, the one-chunk parts beside the final names; finished files stay; a live session means `Busy`). 3 tests (strict names, only this transfer's state removed and nested parts found, bad id and busy refused).
- **`HopError::NotPaired`**: a close code 3 and a TLS handshake alert 40 (a trusted-only receiver) both reach the sender as `NotPaired`, so H3 can say "pair again". Two tests (receiver visibility *everyone*, and *trusted only*, after the receiver forgot the sender).
- **Real multicast**: `tests/discovery.rs` (ignored by default) ran on this PC under a test-named firewall rule through the admin runner: two instances, announcement seen with its name and port, gone after *off*, 2.2 s. It also exercised `hop-firewall.ps1` a second time. Output: `X:\disk-atlas-testing\y5-h\discovery-test.out.txt`. **Finding:** this PC's main network ("Network 2") is a **Public** profile, so Hop's rule (Private and Domain only, on purpose) does not cover it: Hop will not be reachable on a Public network until the user marks it Private. H3 should say so when no device is found on a Public network.
- Crate commit `6036161` (fast-forwarded into `atlas-hop` `main`). A full `cargo test` run once failed `a_cancel_by_the_receiving_user_deletes_the_partial_files` while the app's clippy ran beside it; it passed alone 3 times and in a quiet full run of `--test transfer` (9 passed). A timing test under CPU load, not reproduced.

**Open.**
- missing: nothing in the installer for a just-me install (it cannot elevate; Windows' own first-listen prompt applies and only covers the profile the user picks there) -> H3 (Settings row: "Allow Hop through the firewall" asking for elevation once, via the same script) 
- missing: the app side of the new engine calls: show "pair again" on `HopError::NotPaired`, offer `interrupted::list` and `discard` (a "Discard unfinished transfers" action), hint for Public networks -> H3
- unverified: pairing and a send between two real peers (Windows and WSL Kali, two Windows profiles), pulled network and killed sides mid-file; mDNS across two machines (one PC is verified) -> H4
- unverified: LAN throughput against iperf3 and robocopy to a share (90 % of the link target) -> H4 (carried from H1)
- missing: small-file speed, 935 files/s against robocopy's about 3,100 on the same disk; cause not isolated, needs a profile of the receive path with the walk time taken out -> H4 (carried from H1; it needs the real disk and LAN runs it is measured against)
- unverified: installer run end to end (an elevated install and uninstall on a scratch directory with the rule checked) -> S's installer test pass, with `Z`
- unverified: nothing pushed or published, by rule -> Z

```
NEXT: H3
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## H3 (2026-12-15): Hop in the app

**Done.** App commits `264c4268` and `f172f364` plus the follow-up of this session; `atlas-hop` is wired in by path (`Cargo.toml`, `crates/app/Cargo.toml`). The previous session ended without a hand-off after the code was in; this one checked the tree, rebuilt, took the missing light shot of Settings and wrote this entry.

- **State** (`state/hop.rs`, `state/hop_job.rs`): one `Hop` entity per process owns the `atlas-hop` service, the nearby list, the trusted list, the pairing window and the questions the service asks (pairing request, the code, an offer of files). The service's threads wait on a channel for the user's answer, so no engine call runs on the UI thread. History of finished transfers (`history`, `clear_history`).
- **Transfers** go through the existing queue (`state/transfers.rs`, `views/transfers_window.rs`): send and receive are queue jobs with the same bar and window, no second progress UI.
- **Sidebar**: a *Nearby* section (devices found, "Pair a new device", the pairing countdown, the Public-network hint). **Explorer**: "Send with Hop…" in the context menu (`menus.rs`, `explorer.rs`).
- **Settings page** (`views/settings/hop.rs`, section *Hop*): visibility (off, paired devices only, everyone), device name, download folder, **Windows Firewall** row with "Allow Hop…" (asks for elevation once, via `hop-firewall.ps1`; carried from H2 for the just-me install), a "This network is Public" row (carried from H2), the paired devices (rename, forget, always accept) and unfinished transfers with a **Discard unfinished transfers** action over `interrupted::list` and `interrupted::discard` (carried from H1, H2). `HopError::NotPaired` becomes "pair again" on that device.
- **Screenshots** (scratch profile `X:\disk-atlas-testing\profiles\y5-h`, by pid, debug build): main window dark and light with the Nearby section (`m70564.png`, `P29684.png`), Settings → Hop dark and light (`set-dark.png`, `set-light.png`). The visibility row's description was truncated in dark ("…receive from th"); shortened to "Send and receive files on this network, encrypted" and re-shot in light (`set-light.png`).
- **Gates:** `cargo fmt --all --check` clean; `cargo clippy -p disk-atlas --all-targets --all-features -- -D warnings` 0 errors; `cargo test -p disk-atlas hop` 6 passed (name cleaning, code text, history). Not run: the whole workspace test suite (lean policy; nothing outside the app crate and one installer line changed).

**Not verified in the app:** a real send between two running app instances (pairing sheet, receive sheet, resume after a kill). The engine has that covered by its own tests; the app path is H4's two-instance run.

**Follow-up the same day (Julian: "fix now"): installer end to end, verified.** Admin runner job `20261215-174504-ee3` ran `X:\disk-atlas-testing\y5-h\installer-e2e.ps1` on a debug installer (payload packed by `disk-atlas-pack` from the staged build, no ffmpeg: `tools\package-windows.ps1` stalled on the ffmpeg step and fails under Git Bash because that `tar` reads `X:` as a host). Scratch folder, scratch APPDATA, no service, no Start-menu shortcut, no `--delete-data`; guards refuse to run over a real install or a resident app. Result (`installer-e2e.out.txt`, 0 failures): an **all-users** install makes exactly one rule ("Disk Atlas Hop", inbound allow UDP, Domain and Private, not Public) for the installed `disk-atlas.exe`; the uninstaller removes it, the Apps & features entry and the files, and keeps the settings; a **just-me** install makes no rule; machine and user PATH unchanged. Nothing left behind (no HKLM key, no rule).

**Open.**
- unverified: pairing and a send between two real app instances (Windows and WSL Kali, two Windows profiles), pulled network and killed sides mid-file, mDNS across two machines -> H4
- unverified: LAN throughput against iperf3 and robocopy to a share (90 % of the link target) -> H4
- missing: small-file speed, 935 files/s against robocopy's about 3,100 on the same disk; cause not isolated, needs a profile of the receive path with the walk time taken out -> H4
- unverified: nothing pushed or published, by rule -> Z

```
NEXT: H4
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## H4 (2026-12-15): two real peers

**Done** as far as one PC allows. Tools: `atlas-hop` examples `hop_peer` (listen, pair, send, nearby: a real process per peer, own identity and trust file) and `quic_raw` (raw QUIC with Hop's transport settings, no files), commit `b36e342`, fast-forwarded into the crate's `main`. Logs and scripts in `X:\disk-atlas-testing\y5-h\h4\`.

**Verified with real processes** (Windows to Windows on separate state folders, Windows to WSL Kali over the vEthernet link 172.24.x, Linux to Linux, and the app itself against a peer):
- Pairing: same six-digit code on both screens, Windows to Windows and Windows to Kali (a wrong-fingerprint retry is refused: "peer is not trusted").
- **The app** (scratch profile `y5-h`, by pid, mouse driven): the Nearby section lists a running peer by mDNS on this PC; **Pair** shows "Is the code 670 198 on peerD?", the peer logged 670198; "The codes match" gives "Paired with peerD."; right-click, **Send with Hop…**, pick the device: the file arrived (hash equal); the peer sending to the app showed the **receive sheet** ("peerD wants to send you 1 file", Cancel / Accept / Always accept), Accept: file arrived in Downloads\Hop (I deleted it afterwards). Shots `app5.png` to `app14.png` (dark only).
- Interruptions, 3 GB file, SHA-256 of both ends equal each time: **sender process killed at 5 s**: the receiver keeps its session until the 15 s idle timeout, so an immediate retry gets "Busy" (the app words it "busy with another transfer, try again in a moment"; not changed), a retry after that resumed 641 MB; **receiver killed**: sender fails with a timeout after 15 s, restarted receiver, resume skipped 1.19 GB; **receiver frozen 8 s** (SIGSTOP): the transfer carries on and completes; **frozen 25 s**: sender fails "timed out", after thawing a retry resumed 637 MB.

**Measured** (release builds, this PC, files on `X:` NTFS, Defender on; no LAN):
- 3 GB: Windows to Windows 131 MB/s, Windows to Kali 157 MB/s (10 Gbit virtual link), Kali to Kali loopback 196 MB/s. **Raw QUIC ceiling with the same transport settings and no disk: 189 MB/s Windows loopback, 410 to 464 MB/s Linux loopback** (`quic_raw`). So on Windows the engine is at about 70 to 100 % of what quinn can push here; on Linux about 45 % (disk and hashing; not chased). The Windows ceiling is Windows' UDP path (no segmentation offload in quinn there), not Hop.
- **Small files** (50,000 files, 160 MB, `tree50k`, Windows to Windows): 4 streams 372 to 484 files/s (the 135 s run of this session; H1's 53 s was the best case, Defender scanning makes it vary), **8 streams about 1,100 files/s, 16 streams about 1,000**, `robocopy /E /MT:8` 23 s (2,170 files/s) in the same session. Cause: per-file work (open, read or create, close, rename) is latency-bound under Defender and the sender only kept 4 reads in flight. **Default raised from 4 to 8 streams** (big files unchanged: 168 vs 164 MB/s at 4 vs 16). Still about half of robocopy; the rest is the per-file create, set-time, rename on the receiver.

**Open.**
- unverified: LAN throughput against iperf3 and robocopy to a share (90 % of the link): this PC has one machine, one 1 Gbit port; iperf3 is not installed. The raw ceiling (189 MB/s) is above 1 Gbit (125 MB/s), so a wire should be the limit, but it is not measured -> Julian (hand-check: `hop_peer` from the crate's examples on two machines, `listen` on one, `pair` and `send` on the other)
- unverified: mDNS across two machines (same PC only), pairing and send between two *app* instances on different profiles (one app and one command-line peer were driven; the two are the same engine) -> Julian
- unverified: macOS (hand-check line, as the plan says), sleep of the laptop, a real pulled cable (killed and frozen peers stood in for it)
- missing: small-file speed about half of robocopy (about 1,100 vs 2,170 files/s) -> later, receiver per-file create path
- missing: a resume attempted within 15 s of a killed sender is told Busy (a retry after the idle timeout works); the receiver could drop a dead session when the same trusted sender returns -> later
- unverified: nothing pushed or published, by rule -> Z

```
NEXT: LANE-DONE
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```
