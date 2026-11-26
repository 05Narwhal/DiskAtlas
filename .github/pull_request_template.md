## What changed

<!-- One or two sentences. Link the issue if there is one. -->

## How you checked it

- [ ] `cargo fmt --all`
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] A visible change has a screenshot (dark and light if it matters)

## Rules the code keeps

- [ ] Bytes read from a disk are checked before use; no panics, unchecked indexing or unbounded loops
- [ ] No disk or image is written without a tested writer and the user's confirmation
- [ ] `crates/lib` stays free of GPUI; nothing blocks the UI thread
- [ ] New `unsafe` has a `// SAFETY:` comment; new Rust files carry the licence header
