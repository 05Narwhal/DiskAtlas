# Lane L progress (X2: the look)

Worktree `.worktrees/lane-l`, branch `lane-l-look`. Plan: `.claude/docs/x2-lanes.md`. Spec: `design/x2-look-reach-preview.md` section 2.

## L1: theme engine and glass (2026-11-18, Sonnet)

### Done

- `theme/data.rs`: `ThemeData` (meta, colors, glass, shape, density, fonts, icons, syntax, warnings), the `theme.toml` reader and its validation (clamps, bad colours fall back to the base, unknown keys reported, contrast warning below 4.5:1, `extends` to depth 4 with loop detection, ids restricted to `[A-Za-z0-9_-]`, theme file at most 64 KB, fonts at most 4 files of 8 MB with a font header, icons at most 64 files of 256 KB that must parse with `usvg`, only icons that exist are replaced). Built-in `day` and `night` are `assets/themes/<id>/theme.toml`, embedded with `include_str!`; a test proves they equal the compiled-in palettes.
- `theme/library.rs`: `Library` global (built-ins plus `<config>/themes/<id>/`), `scan`, a signature of mtimes and sizes, and `watch`: a 1 s poll on the background executor that re-reads only when the signature changed and installs the result on the UI thread (no watcher dependency).
- `theme/mod.rs`: `Theme` now carries `colors`, `glass`, `transparency`, `shape`, `density`, `syntax`, `id`, `name`, `warnings`. `apply_setting` picks the theme of the slot (`theme.day` / `theme.night` settings keys, family prefix `theme.`; `theme` stays System/Light/Dark, so saved settings migrate untouched). Every change cross-fades the palette over `motion::QUICK` (instant with reduced motion). `refresh_backgrounds` calls `Window::set_background_appearance` on every window, so the Transparency switch and a live theme change need no restart (it exists in GPUI 0.2.2).
- Glass: window blur only when theme `glass.enabled` and `window_blur` and the Transparency setting (the existing `window_material` key, relabelled) are all on. New windows read `theme::window_background(cx)`. **The built-ins ship `glass.enabled = false`**: L1 changes no layout and the chrome alphas are not applied anywhere yet. L7 turns glass on and applies `sidebar_alpha` and friends.
- Fonts: `fonts::activate` registers a theme's font files once (hash dedupe), falls back to the bundled face per role if a family is missing, and returns notes. `ui_font()` and `mono_font()` read the active family, so no call site changed.
- Icons: `assets::set_overrides` makes the active theme's `icons/*.svg` win in `Assets::load`. GPUI caches rasterised SVGs by path, so an already-drawn icon may keep its picture until restart (said in `docs/themes.md`).
- Settings › Appearance: theme cards (mini preview in the theme's own colours, one row for the light slot and one for the dark slot, selected outline fades in, keyboard focus per card, Enter and Space), the notes of the active theme and the folders that failed to load, "Open themes folder". Picking a theme of the other slot switches Light/Dark so the pick shows at once. The Transparency row is the old `window_material` setting.
- `docs/themes.md` written.
- Wired into components with no call-site change: `density.row_height` and `density.sidebar_row` (through `scale::Density`, whose Compact and Roomy steps are offsets of them; built-ins hold today's 30 and 28).
- Tests: `theme::data` (embedded themes equal today's look, overrides apply, hostile values, unreadable and looping themes, depth cap, hex strictness, contrast warning), `theme::library` (scan with broken, huge, reserved and stray folders; signature follows edits; icon and font checks).
- New dependency (rule 7): `toml` 1.x (MIT OR Apache-2.0, already in `Cargo.lock` through GPUI's tree). Used as a plain table, no serde derive.

### Not done, and why

- **Literal sweep**: colour literals in `components/` and `views/` are already gone (2 `rgb(` in `log_console.rs`). The sizes go through `scale::{space, radius, size}` and `theme::metrics` consts, not theme fields: hundreds of sites. L2 to L7 move each screen onto `theme.shape` / `theme.density` as they redesign it; only the two row heights are live so far. `shape.*`, `density.bar_height`, `tile_gap`, `scrollbar*`, `fonts.size*` and `glass.*_alpha` are parsed, clamped and carried in `Theme`, but no component reads them yet. `syntax` is ready for P1.
- Built-in `density.bar_height` is the spec's 36 (the command bar L2 builds), not read yet. Spec's 24/26 for row and sidebar row were not used: today's look is 30/28 and L1 changes no layout. L2 and L7 move the numbers.
- The OS reduce-transparency setting is not read (GPUI exposes nothing; Windows needs `unsafe` WinRT). Left as an ask for lane S if wanted.
- Windows 10 acrylic lag was not measured (Windows 11 machine). Glass is off in the built-ins, so nothing lags by default.

### Asks for other lanes

- Lane S: none required for L1. Optional: reduce-transparency read (see above).
- Lanes P and S: add new colour tokens to the theme files (`assets/themes/*/theme.toml`) and the two palettes in `theme/colors.rs` together; `Colors::set` needs a key per field. `Syntax` already exists for P1.

### Surprising

- `scale::Density` was never read from the `density` setting (every call uses `Density::default()`), so the existing Row height setting does nothing today. Not fixed here.
- Python rewriting files on this machine converts LF to CRLF; the repo's files are CRLF in the working copy (autocrlf), so that is fine. Use scripts in the scratchpad, not `python -c` with quotes, because the shell hook mangles them.

### Hand-check for Julian (after all lanes merge)

- Settings › Appearance: two rows of theme cards; click Night then Day; the whole window cross-fades; Light/Dark switches when the card is for the other slot.
- Drop a copy of `assets/themes/night/theme.toml` into `%APPDATA%\DiskAtlas\themes\mine\`, set `extends = "night"`, change `mark`; it appears within a second and the colour changes as you save.
- A broken `theme.toml` shows a note in Settings, never a crash.
- With a glass theme (`[glass] enabled = true`), the Transparency switch turns the window blur on and off live. On Windows 10, check resize lag.

### Checkpoint

fmt, clippy `-D warnings` and `cargo test --workspace` (1162 lib, 914 app) pass. Dark and light screenshots of Settings > Appearance checked. `dev` fast-forwarded to `84b42ca` on 2026-11-18. Other lanes: rebase on `dev` to get the theme engine. L2 is next.
