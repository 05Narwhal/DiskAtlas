# X7 progress

One session at a time, units in order (`../x7-lanes.md`).

| Unit | State | Notes |
|---|---|---|
| U1 | done | session 1 (Opus), 2026-11-25 |
| U2 | open | |
| U3 | open | |
| U4 | open | |
| U5 | open | |
| U6 | open | |

## Log

### U1 (session 1, Opus, 2026-11-25)

- Item 1: skip chevrons without the circle (`views/media_view.rs` `Skip`, `skip_ripple`; tokens in `theme/motion.rs`, `theme/mod.rs` metrics, `Colors::media_shadow`). Tests: `the_skip_chevrons_hold_then_fade`, `the_chevrons_light_one_after_another`, `a_repeated_skip_adds_up_and_restarts_without_a_jump`.
- Item 2: Details tab is a variable-height `list()` whose values wrap (`views/preview.rs` `detail_row`); Properties header name wraps and the header grows (`views/properties.rs`). Cause and fix lines in the spec's "Changes during build".
- Checked: clippy `-D warnings` on `disk-atlas`; tests `media_view`, `properties`, `facts`; the dev build on a generated 60 s H.264 file named "Pegasus 3 2026 1080p Chinese WEB-DL H264 AAC-PegasusReleaseGroupWithAVeryLongName.mp4". Dark shots in `shots/x7/`: `u1-skip-forward-dark.png`, `u1-skip-back-dark.png` (mid-run), `u1-details-fullscreen-dark.png` (the glass, 1920x1080), `u1-details-narrow-dark.png` (smallest Quick Look window), `u1-properties-narrow-dark.png`. Settings file backed up and restored.
- Not checked: light theme (U6), reduced motion by eye (covered by the tests), the skip on Julian's own films.
- For Julian, by hand: press Right and Left a few times fast in a playing video: the chevrons should run without jumping and the count should add.
- Seen, outside U1 (spec "Changes during build"): three other places clip long text with no `…` (same GPUI cause), and the Details tab's page under the full-screen top bar.
