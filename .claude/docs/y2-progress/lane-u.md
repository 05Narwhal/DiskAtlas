# Lane U progress

## U1 (done, 2026-11-28)
Items 8, 9, 10, 11, 15 row, 29 (light cards, Start with Windows). Files: views/settings.rs, state/settings.rs, lifecycle.rs, platform/integration.rs, platform/single_instance.rs.
- Dot centred on the label's first line; preview centred; segments become a dropdown when room (window - 280) < 420 px or labels don't fit (`segments_fit`, tested); min width stays 640.
- Themes group and its dead code removed; Experimental row added (`experimental.enabled`, off).
- Light cards get a hairline border (light only). Tagged debug instances skip the real Run key (set_resident_run, migrate).
- Checks: clippy -D warnings clean, `cargo test -p disk-atlas settings` 44 passed. Dark screenshots at ~760 px: General and Keyboard (presets row is a dropdown there). Not shot: light theme, exactly 640 px (Z does light).
- Built with CARGO_BUILD_JOBS=2 after a memory-pressure kill at 4.
- Advisor: 1 call (before commit); followed.
- For H1: switch the Experimental help to `writable_formats()` when it exists.
