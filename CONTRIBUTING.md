# Contributing to Disk Atlas

Thanks for helping. Bug reports, disk images that break something, and pull requests are all welcome. Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## Reporting a bug

Use the **Bug report** issue form. The most useful reports say:

- the disk or image format (HFS+, APFS, NTFS, DMG, …) and where it came from (macOS version, camera,
  Linux distribution);
- what you did, what you expected and what happened;
- the Disk Atlas version (Settings › About) and your operating system and its version.

Please do not attach images of real disks with personal files on them. If a format bug needs an
image, a small one made for the purpose is ideal.

## Pull requests

1. Open an issue first for anything bigger than a small fix, so the approach can be agreed.
2. Branch from `main`, keep the change focused, and match the style of the code around it.
3. Before you push:

   ```bash
   cargo fmt --all
   cargo clippy --workspace --all-targets --all-features -- -D warnings
   cargo test --workspace
   ```

4. Describe what changed and how you checked it. For a visible change, add a screenshot.

### Rules the code keeps

- **Bytes on a disk are hostile.** Every length, offset, count and index read from a disk is checked
  before use. Parsers return errors; they never panic, never index unchecked, never do unchecked
  arithmetic on disk values and never loop without a bound. A new parser of raw bytes gets a fuzz
  target in `fuzz/fuzz_targets/`.
- **No silent writes.** A disk or image is only written when its format has a tested writer and the
  user confirmed the action.
- **The engine has no UI.** `crates/lib` never depends on GPUI; it exposes a blocking, thread-safe
  API. Async work and UI state live in `crates/app`.
- **Nothing blocks the UI thread.** Disk and filesystem work runs in the background.
- **`unsafe`** needs a `// SAFETY:` comment explaining why it is sound.
- Every Rust source file starts with the GPL licence header used in `crates/lib/src/lib.rs`.

### Format readers

The filesystem, image, partition and encryption readers live in their own repositories as the
`atlas-*` crates (`MIT OR Apache-2.0`), listed in the [README](README.md#the-libraries). A fix to a
reader belongs there.

## Licence

By contributing you agree that your contribution is licensed under the GPL-3.0-or-later, the
licence of this repository (or `MIT OR Apache-2.0` for the `atlas-*` crates).
