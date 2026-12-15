# Lane H progress (Hop)

## H0 (2026-12-15): `atlas-hop` skeleton, design note, parsers, fuzz target

**Done.** New crate `atlas-hop` 26.2.0-a (`MIT OR Apache-2.0`) in `Libraries\Rust\atlas-hop`, built in the sibling worktree `atlas-hop-y5h` (branch `y5-h`), fast-forwarded into its `main` (commit `7ae2471`). The app's `Cargo.toml` is untouched: nothing uses the crate until H3.

- `src/frame.rs`: frames `type u8 | len u32 | payload`, per-type caps checked before allocation; Hello, ManifestPage, ManifestEnd, Reply, Chunk, FileDone, Cancel with encode and parse.
- `src/manifest.rs`: paged manifest, `ManifestBuilder` (duplicates, file-as-parent in either order, `u64` overflow, totals, a 256 MiB path-memory cap), `check_chunk`, and `check_target(TargetPolicy)` which classifies (not rejects) names a receiver cannot hold: Windows device names, `<>"|?*`, trailing dot or space, UTF-16 length, case and normalisation collisions through `atlas-casefold`.
- `src/path.rs`: the hard wire-path check (`..`, `.`, empty and absolute, drive letters, `\`, `:`, control characters, dot-and-space names, caps 4,096 / 255 / 128).
- `DESIGN.md`: frame format, manifest, journal, pairing, mDNS, dependency table with licences, name policy.
- `fuzz/fuzz_targets/frames.rs` (frame streams into the parsers and builder), seeds from `tests/seeds.rs`.
- Library lints deny `indexing_slicing`, `arithmetic_side_effects`, `unwrap_used`, `expect_used`, `panic`; `unsafe` forbidden.

**Gates run:** `cargo fmt --check`, clippy `-D warnings` with `--all-targets --all-features` and with `--lib` and no features, `cargo test` (18 tests: one per hostile class, round trips, 50,000 files in pages, a 20 GB sparse file's chunk maths), `cargo check` of the fuzz crate. The fuzz target **was not run** (Windows has no libFuzzer): see Open.

**Refinements to the plan (all in DESIGN.md, none reverse a decision):**
1. Chunk hashes travel with each chunk, not in the manifest (hashing every file before sending would read everything twice and delay the start; rule 11). The file hash is BLAKE3 over the ordered chunk hashes.
2. The manifest is paged, with an end frame of totals.
3. **Pairing is commit-reveal, not a bare 6-digit exporter digest.** The plan's version is grindable by a man in the middle (20 bits, retry the handshake about a million times). H2 builds the commit-reveal described in DESIGN.md (advisor review at commit, per the plan).
4. Names a receiver cannot hold are classified, not rejected; default action is rename, skip optional.

**Dependencies (recorded, not added):** `quinn` 0.11.12 and `rustls` 0.23 are already in the app's lock; crypto provider **`ring`** (Apache-2.0 AND ISC, already in the lock, GPL-compatible; `aws-lc-rs` is also compatible but a second C build); **`rcgen` replaces `ed25519-dalek`** (the identity key is the certificate key); `blake3` 1.8.7, `mdns-sd` 0.23.0 (Apache-2.0 OR MIT). The 18-month release check is for the session that adds each (H1, H2). `atlas-casefold` is the one dependency in use.

**Open.**
- (owner: checkpoint, WSL) Run the fuzz target in WSL at the next checkpoint: `ATLAS_HOP_FUZZ_SEEDS=$PWD/fuzz/seeds/frames cargo test --test seeds -- --ignored` then `cargo +nightly fuzz run --fuzz-dir fuzz frames fuzz/seeds/frames -- -max_len=1048576` (seeds already written to `X:\disk-atlas-testing\y5-h\seeds`).
- (owner: H1) H1 adds the journal parser and gives it its own fuzz target, adds the `Resume` frame (reserved type range 8 to 15) and verifies the release date of each crate it adds.
- (owner: H2) H2 adds `PairCommit` and `PairReveal` (type range 16 to 31).
- Nothing pushed or published (owner: Z).

```
NEXT: H1
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```
