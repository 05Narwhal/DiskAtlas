# Lane Z progress (Y2)

## Z (2026-11-29)
Done on `dev` (main checkout): `cargo fmt --all` (hover_tween.rs of lane U was unformatted: D5 had put it back; now formatted), clippy `-D warnings` for the workspace (one fix: a useless `Arc::from` in `crates/lib/examples/speed_sweep.rs`), `cargo test --workspace` once: 2071 passed, 53 ignored. `graphify update .` done. Committed `f9bd1a8`. All six lane branches are at `dev` (0 commits ahead). `hand-check.md` written.
Left for Z2: dark and light screenshots of each changed screen (B3's storage bar on an indexed drive, U's Settings at 640 px and full width, T tabs, D conflict and drag, L columns), then the docs site (`Websites\Vite\disk-atlas-website`, read its CLAUDE.md; format table: HFS/HFS+ write behind Experimental, NTFS/APFS read, writers coming; **preview** deploy only, send Julian the link). Roadmap Y2 entry update; remove Y2 worktrees only when Julian says so.
Advisor calls: none.

## Z2 (2026-11-29)
Docs site (`Websites\Vite\disk-atlas-website`, commit `0de4945`): formats lead, "Read-only unless you say so" card, site description and the docs crate intro now say HFS/HFS+ write behind Experimental, everything else read-only (NTFS/APFS writers coming). `yarn lint` and `yarn build` pass. **Preview deploy NOT done**: the auto-mode classifier denied `vercel deploy`; Julian runs `vercel deploy --yes` in that folder (no `--prod`). Roadmap Y2 entry updated. Dark/light screenshots of changed screens NOT taken (no UI session budget used; hand-check item 13 still needs the indexed-drive bar looked at by Julian). Worktrees stay until Julian says.
Advisor calls: none.
