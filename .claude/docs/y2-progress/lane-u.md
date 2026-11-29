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

## U2 (done, 2026-11-29)
Item 12 (R) and the hover tween helper. Files: views/settings/accent.rs, theme/mod.rs, components/hover_tween.rs (new), components/mod.rs, views/settings.rs (section list), design file "Changes during build".
- Pill: fixed 160 px preview column, note always laid out (opacity). Screenshot at 5-colour spot check (custom pink with note, teal preset without): pill 481–641 in both.
- Blur: `fade_in` faded toward the unveiled palette (glass alpha climbed to opaque, then snapped back); now fades toward `shown_colors`. Background re-apply only on a material change (guess). Live blur drop not traced; Julian to confirm.
- `hover_tween(element, name, index, rest, over, window, cx)`: used by the Settings section list. Lane T can use it once on dev.
- Checks: clippy -D warnings clean, `cargo test -p disk-atlas hover_tween` 1 passed. Dark only; light in Z.
- Advisor: 1 call (before commit): found the fade_in cause and the animation-id collision; both fixed.
