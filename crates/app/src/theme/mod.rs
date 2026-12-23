// Disk Atlas - A cross-platform filesystem explorer.
//
// Copyright (C) 2026 Julian A. Loy.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
//
// See the LICENSE file for the full license text.

//! Design tokens: colors for day and night, the interface typeface, sizes.
//!
//! The redesign tokens (`ui-design.md` Tokens and Motion) are `colors`, `scale`, `motion` and
//! `glyphs`; `metrics` keeps the sizes the redesign has no token for (columns, icons, the disk
//! strip, Quick Look).
//!
//! Components read everything from here; no color, size or font literal belongs anywhere else.
#![allow(dead_code)] // Tokens and icons are a fixed vocabulary; some have no user until a later milestone.

pub mod colors;
pub mod data;
pub mod fonts;
pub mod glyphs;
pub mod library;
pub mod motion;
pub mod scale;

use std::{sync::Arc, time::Instant};

use gpui::{App, BorrowAppContext, Global, WindowAppearance, WindowBackgroundAppearance};

pub use colors::Colors;
pub use data::{Density, Glass, Shape, Syntax, ThemeData};
pub use glyphs::{Glyph, Icon};
pub use library::Library;

/// Which of the two palettes is in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    /// Light palette.
    Day,
    /// Dark palette.
    Night,
}

impl From<WindowAppearance> for Appearance {
    fn from(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Night,
            _ => Self::Day,
        }
    }
}

/// The active theme, stored as a GPUI global. Components read `colors`, `shape`, `density` and
/// `syntax` from it and never use a literal for what a theme can set (`x2` 2.1).
pub struct Theme {
    /// Day or night: the slot this theme fills.
    pub appearance: Appearance,
    /// The palette. While a change is fading in, the mix of the old and the new.
    pub colors: Colors,
    /// Chrome translucency the theme asks for.
    pub glass: Glass,
    /// Whether the Transparency setting allows glass at all.
    pub transparency: bool,
    pub shape: Shape,
    pub density: Density,
    pub syntax: Syntax,
    /// The theme this is.
    pub id: String,
    /// Its display name.
    pub name: String,
    /// What the loader changed or refused when it read the theme.
    pub warnings: Vec<String>,
    /// The settled theme: what `colors` becomes when a fade ends.
    data: Arc<ThemeData>,
}

impl Global for Theme {}

impl Theme {
    /// A built-in theme of `appearance`.
    fn new(appearance: Appearance) -> Self {
        Self::from_data(Arc::new(ThemeData::builtin(appearance)), true)
    }

    fn from_data(data: Arc<ThemeData>, transparency: bool) -> Self {
        Self {
            appearance: data.meta.appearance,
            colors: shown_colors(&data, transparency),
            glass: data.glass,
            transparency,
            shape: data.shape,
            density: data.density,
            syntax: data.syntax,
            id: data.meta.id.clone(),
            name: data.meta.name.clone(),
            warnings: data.warnings.clone(),
            data,
        }
    }

    /// The current theme. Panics only if `theme::init` was never called.
    pub fn get(cx: &App) -> &Theme {
        cx.global::<Theme>()
    }

    /// Whether glass is on: the theme asks for it and the Transparency setting allows it.
    pub fn glass_on(&self) -> bool {
        self.transparency && self.glass.enabled
    }

    /// The one-pixel highlight along the top of menus, tooltips and toasts: a light rim that
    /// catches the light on glass. Without glass the plain separator colour.
    pub fn edge(&self) -> gpui::Hsla {
        if !self.glass_on() {
            return self.colors.line;
        }
        match self.appearance {
            Appearance::Night => gpui::hsla(0., 0., 1., 0.14),
            Appearance::Day => gpui::hsla(0., 0., 1., 0.85),
        }
    }

    /// How a window's background is drawn now: blurred with glass, opaque without.
    pub fn window_background(&self) -> WindowBackgroundAppearance {
        if self.glass_on() && self.glass.window_blur {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        }
    }
}

/// How a window opened now should draw its background.
pub fn window_background(cx: &App) -> WindowBackgroundAppearance {
    cx.try_global::<Theme>()
        .map_or(WindowBackgroundAppearance::Opaque, Theme::window_background)
}

/// The palette to use: the `theme` setting (`system`, `light`, `dark`; `day` and `night` are read as those) over the system's own.
pub fn resolve(setting: &str, system: Appearance) -> Appearance {
    match setting {
        "light" | "day" => Appearance::Day,
        "dark" | "night" => Appearance::Night,
        _ => system,
    }
}

/// The settings key holding the id of the theme chosen for a slot.
pub fn slot_key(slot: Appearance) -> &'static str {
    match slot {
        Appearance::Day => "theme.day",
        Appearance::Night => "theme.night",
    }
}

/// The theme for `slot`: the one the user chose for it if it is installed and fits the slot,
/// else the slot's built-in.
fn chosen(slot: Appearance, cx: &App) -> Arc<ThemeData> {
    let settings = cx.try_global::<crate::state::settings::Settings>();
    let id = settings.and_then(|s| s.dynamic(slot_key(slot)));
    let library = cx.try_global::<Library>();
    id.and_then(|id| library?.get(id))
        .filter(|theme| theme.meta.appearance == slot)
        .cloned()
        .unwrap_or_else(|| {
            let builtin = match slot {
                Appearance::Day => data::DAY_ID,
                Appearance::Night => data::NIGHT_ID,
            };
            library
                .and_then(|l| l.get(builtin).cloned())
                .unwrap_or_else(|| Arc::new(ThemeData::builtin(slot)))
        })
}

/// `data` in the colour of the Accent colour setting. Only the built-in themes follow it; a
/// theme from the themes folder keeps its own.
fn with_accent(data: Arc<ThemeData>, cx: &App) -> Arc<ThemeData> {
    let settings = cx.try_global::<crate::state::settings::Settings>();
    let Some(settings) = settings.filter(|_| data.meta.builtin) else {
        return data;
    };
    let night = data.meta.appearance == Appearance::Night;
    let mut colors = data.colors;
    colors.set_accent(
        settings.choice_of("accent"),
        settings.text_of("accent_custom"),
        night,
    );
    if colors == data.colors {
        return data;
    }
    let mut data = (*data).clone();
    data.colors = colors;
    Arc::new(data)
}

/// Applies the `theme` setting (when the settings are loaded) over `system`, picks the theme of
/// that slot, and installs it. A theme that differs from the current one fades in.
pub fn apply_setting(system: Appearance, cx: &mut App) {
    let (mode, transparency) = cx
        .try_global::<crate::state::settings::Settings>()
        .map_or(("system", true), |s| {
            (s.choice_of("theme"), s.bool_of("window_material"))
        });
    let slot = resolve(mode, system);
    let data = with_accent(chosen(slot, cx), cx);
    install(data, transparency, cx);
}

/// Makes `data` the current theme. The palette fades from the old one over `motion::QUICK`
/// (at once with reduced motion); everything else switches at once.
fn install(data: Arc<ThemeData>, transparency: bool, cx: &mut App) {
    let previous = cx.try_global::<Theme>();
    if let Some(current) = previous
        && current.transparency == transparency
        && (Arc::ptr_eq(&current.data, &data) || *current.data == *data)
    {
        return;
    }
    let from = previous.map(|t| t.colors);
    let was_background = previous.map(Theme::window_background);
    let mut theme = Theme::from_data(data.clone(), transparency);
    let font_notes = fonts::activate(&data.fonts, cx);
    theme.warnings.extend(font_notes);
    crate::assets::set_overrides(&data.icons.overrides);
    scale::set_row_bases(data.density.row_height, data.density.sidebar_row);
    scale::radius::set_shape(
        data.shape.radius_small,
        data.shape.radius,
        data.shape.radius_large,
    );
    let target = shown_colors(&data, transparency);
    let fade = from.filter(|from| *from != target);
    if let Some(from) = fade {
        theme.colors = from;
    }
    let background = theme.window_background();
    cx.set_global(theme);
    // Only a change of material touches the window: re-applying the same blur makes the
    // compositor drop it for a moment (y2 U2, item 12).
    refresh_backgrounds(cx, was_background != Some(background));
    cx.refresh_windows();
    if let Some(from) = fade {
        if motion::reduced(cx) {
            settle(&data, cx);
        } else {
            fade_in(from, target, data, cx);
        }
    }
}

/// The palette a window draws: with glass on, the chrome, content and menu surfaces take the
/// theme's alphas so the blurred window shows through (`x2` 2.7).
fn shown_colors(data: &ThemeData, transparency: bool) -> Colors {
    let mut colors = data.colors;
    if transparency && data.glass.enabled {
        let veil = |c: gpui::Hsla, a: f32| gpui::Hsla { a: c.a * a, ..c };
        colors.chrome = veil(colors.chrome, data.glass.sidebar_alpha);
        colors.sheet = veil(colors.sheet, data.glass.list_alpha);
        // `raised` (menus, popovers, cards) stays opaque (y1 U3): GPUI blurs only what is behind the
        // window, so a veiled menu showed the crisp rows under it through its own text.
    }
    colors
}

/// Sets the settled palette, keeping the notes the install added.
fn settle(data: &Arc<ThemeData>, cx: &mut App) {
    cx.update_global::<Theme, _>(|theme, _| {
        if Arc::ptr_eq(&theme.data, data) || *theme.data == **data {
            theme.colors = shown_colors(data, theme.transparency);
        }
    });
    cx.refresh_windows();
}

/// Moves the palette from `from` to the theme's own, one step per frame.
fn fade_in(from: Colors, target: Colors, data: Arc<ThemeData>, cx: &mut App) {
    let timing = motion::QUICK;
    let started = Instant::now();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(16))
                .await;
            let t = (started.elapsed().as_secs_f32() / timing.duration.as_secs_f32()).min(1.);
            let eased = timing.easing.apply(t);
            let data = data.clone();
            let alive = cx.update(move |cx| {
                // A newer theme replaced this one: stop.
                let Some(theme) = cx.try_global::<Theme>() else {
                    return false;
                };
                if !Arc::ptr_eq(&theme.data, &data) && *theme.data != *data {
                    return false;
                }
                if t >= 1. {
                    settle(&data, cx);
                    return false;
                }
                // Toward the palette the window will settle on (veiled with glass), so the glass
                // alpha never climbs toward opaque mid-fade and hides the blur (y2 U2).
                let mixed = from.mixed(&target, eased);
                cx.update_global::<Theme, _>(|theme, _| theme.colors = mixed);
                cx.refresh_windows();
                true
            });
            if !matches!(alive, Ok(true)) {
                return;
            }
        }
    })
    .detach();
}

/// Applies the glass state and the matching window icon to every open window, without a restart.
fn refresh_backgrounds(cx: &mut App, background_changed: bool) {
    let background = window_background(cx);
    let appearance = cx.try_global::<Theme>().map(|theme| theme.appearance);
    for handle in cx.windows() {
        let _ = handle.update(cx, |_, window, _| {
            if background_changed {
                window.set_background_appearance(background);
            }
            // The window icon follows the theme: the light logo in Day, the dark one in Night.
            if let Some(appearance) = appearance {
                crate::platform::window_icon::apply(window, appearance);
            }
        });
    }
}

/// Replaces the installed themes (the folder changed) and re-applies the current one.
pub fn install_library(library: Library, cx: &mut App) {
    cx.set_global(library);
    let system: Appearance = cx.window_appearance().into();
    apply_setting(system, cx);
}

/// Loads the bundled fonts, reads the themes folder and installs the theme of the current slot.
/// Call once at startup, after the settings are loaded.
pub fn init(cx: &mut App) -> anyhow::Result<()> {
    // The built-in fonts first: a theme that fails still needs text.
    let loaded = fonts::load(cx);
    let library = library::themes_dir()
        .filter(|dir| dir.is_dir())
        .map_or_else(Library::builtins, |dir| Library::scan(&dir));
    cx.set_global(library);
    let system: Appearance = cx.window_appearance().into();
    apply_setting(system, cx);
    library::watch(cx);
    loaded
}

/// Sizes from ui-design.md "Metrics" and "Type".
pub mod metrics {
    use gpui::{Pixels, px};

    /// Horizontal inset of list rows and the column header from the list's edges.
    pub const ROW_INSET: Pixels = px(6.);
    /// The Finder label dot before a name.
    pub const LABEL_DOT: Pixels = px(8.);
    /// Horizontal padding inside a list row, a sidebar row and the column header.
    pub const ROW_PADDING: Pixels = px(10.);
    /// Gap between columns of the file list.
    pub const COLUMN_GAP: Pixels = px(14.);
    /// The folder chevron after a name in the Columns view: its width, its height, and the room
    /// a compact row keeps for it after the name.
    pub const COLUMNS_CHEVRON_W: Pixels = px(6.);
    pub const COLUMNS_CHEVRON_H: Pixels = px(10.);
    pub const COLUMNS_CHEVRON_ROOM: Pixels = px(8.);
    /// Smallest width of the Name column; it takes the space the others leave.
    pub const COLUMN_NAME_MIN: Pixels = px(120.);
    /// Smallest width of the Folder column in search results; it shares the free space with the
    /// Name column.
    pub const COLUMN_FOLDER_MIN: Pixels = px(160.);
    /// Width of the Modified column.
    pub const COLUMN_MODIFIED: Pixels = px(128.);
    /// Width of the Size column: wide enough for "over 999.9 GB" and "1023.9 GB…" (folder sizes
    /// of the host, R14.3).
    pub const COLUMN_SIZE: Pixels = px(96.);
    /// Width of the Resource fork column.
    pub const COLUMN_RESOURCE_FORK: Pixels = px(84.);
    /// Width of the Kind column.
    pub const COLUMN_KIND: Pixels = px(180.);
    /// Folder and file icons in the list.
    pub const ICON: Pixels = px(16.);
    /// Glyphs in top bar buttons.
    pub const ICON_SMALL: Pixels = px(14.);
    /// Glyphs in the window's caption buttons.
    pub const ICON_CAPTION: Pixels = px(12.);
    /// Gap between a row's icon and its name.
    pub const ICON_GAP: Pixels = px(9.);
    /// Width of the breadcrumb separator.
    pub const CHEVRON_WIDTH: Pixels = px(6.);
    /// Height of the breadcrumb separator.
    pub const CHEVRON_HEIGHT: Pixels = px(10.);
    /// Width of a window caption button (minimize, maximize, close).
    pub const CAPTION_BUTTON_WIDTH: Pixels = px(46.);
    /// Height of a window caption button.
    pub const CAPTION_BUTTON_HEIGHT: Pixels = px(32.);
    /// Height of the hairline between the window controls and the caption buttons.
    pub const CAPTION_DIVIDER_HEIGHT: Pixels = px(16.);
    /// Width of that hairline.
    pub const CAPTION_DIVIDER_WIDTH: Pixels = px(1.);
    /// Height of the strip along the top edge that resizes the window on Windows. Matches the
    /// band GPUI hit-tests as the top resize edge (`SM_CYFRAME` at 100% scale).
    pub const WINDOW_RESIZE_BAND: Pixels = px(4.);
    /// Space kept free at the left of the top bar for the macOS window buttons.
    pub const TRAFFIC_LIGHT_SPACE: Pixels = px(72.);
    /// Diameter of the dot before a volume in the sidebar.
    pub const DOT: Pixels = px(6.);
    /// Height of the bar of partitions under a disk in the sidebar.
    pub const DISK_BAR_HEIGHT: Pixels = px(4.);
    /// Side of the kind tile in the details pane's preview well.
    pub const DETAILS_KIND_TILE: Pixels = px(64.);
    /// Side of the glyph on that tile (the 16 px glyph, drawn at twice its size).
    pub const DETAILS_KIND_ICON: Pixels = px(32.);
    /// Height of the preview well in the details pane.
    pub const PREVIEW_WELL_HEIGHT: Pixels = px(132.);
    /// Width of the label column in the details pane's list of facts.
    pub const DETAILS_LABEL_WIDTH: Pixels = px(84.);
    /// Width of the Details tab's label column.
    pub const QUICK_LOOK_LABEL_WIDTH: Pixels = px(168.);
    /// Width of the Quick Look window when it first opens.
    pub const QUICK_LOOK_WINDOW_WIDTH: Pixels = px(840.);
    /// Height of the Quick Look window when it first opens.
    pub const QUICK_LOOK_WINDOW_HEIGHT: Pixels = px(560.);
    /// Smallest width of the Quick Look window.
    pub const QUICK_LOOK_MIN_WIDTH: Pixels = px(480.);
    /// Smallest height of the Quick Look window.
    pub const QUICK_LOOK_MIN_HEIGHT: Pixels = px(360.);
    /// Height of the title bar of an auxiliary window (`views/aux_window.rs`).
    pub const AUX_BAR_HEIGHT: Pixels = px(32.);
    /// Where macOS places the traffic lights inside that bar.
    pub const AUX_TRAFFIC_LIGHT_X: Pixels = px(14.);
    pub const AUX_TRAFFIC_LIGHT_Y: Pixels = px(10.);
    /// Height of one line of text in the Quick Look preview (13 px type).
    pub const QUICK_LOOK_LINE_HEIGHT: Pixels = px(18.);
    /// Height of one row of the Quick Look Details tab.
    pub const QUICK_LOOK_ROW_HEIGHT: Pixels = px(26.);
    /// How far past the visible rows the Details list lays out, for smooth scrolling.
    pub const QUICK_LOOK_DETAILS_OVERDRAW: Pixels = px(260.);
    /// Height of a Quick Look tab button.
    pub const QUICK_LOOK_TAB_HEIGHT: Pixels = px(28.);
    /// Height of the Quick Look header (`r1-redesign.md` 5.2).
    pub const QUICK_LOOK_HEADER_HEIGHT: Pixels = px(56.);
    /// Height of the full screen Quick Look's top bar and of the zone that shows it (W10).
    pub const QUICK_LOOK_BAR_HEIGHT: Pixels = px(64.);
    /// Width of the full screen Details glass panel (Y11).
    pub const QUICK_LOOK_FULL_DETAILS_WIDTH: Pixels = px(360.);
    /// Label column of the Details rows inside the glass panel.
    pub const QUICK_LOOK_GLASS_LABEL_WIDTH: Pixels = px(96.);
    /// Gap between the Details glass panel and the window edge, and below the top bar.
    pub const QUICK_LOOK_FULL_DETAILS_INSET: Pixels = px(12.);
    /// Alpha of the Details glass panel's black fill.
    pub const QUICK_LOOK_FULL_DETAILS_GLASS: f32 = 0.78;
    /// Top alpha of the top bar's scrim.
    pub const QUICK_LOOK_BAR_SCRIM: f32 = 0.72;
    /// How far down the bar its scrim holds full strength before fading out: past its controls,
    /// so they read over a white page.
    pub const QUICK_LOOK_BAR_SOLID: f32 = 0.6;
    /// Side of the kind tile in the Quick Look header.
    pub const QUICK_LOOK_KIND_TILE: Pixels = px(32.);
    /// The narrowest the header's kind tile, name and type get together: in a narrow window the
    /// tabs move off centre instead of squeezing them.
    pub const QUICK_LOOK_HEADING_MIN: Pixels = px(196.);
    /// The narrowest the full screen bar's title gets before the format controls give way.
    pub const QUICK_LOOK_FULL_TITLE_MIN: Pixels = px(160.);
    /// Side of the file icon drawn on the kind tile.
    pub const QUICK_LOOK_KIND_ICON: Pixels = px(18.);
    /// Height of a segment of the Quick Look tabs.
    pub const QUICK_LOOK_SEGMENT_HEIGHT: Pixels = px(30.);
    /// Side padding of a segment of the Quick Look tabs.
    pub const QUICK_LOOK_SEGMENT_PADDING: Pixels = px(16.);
    /// Space between the segmented control's edge and its segments.
    pub const QUICK_LOOK_SEGMENT_INSET: Pixels = px(2.);
    /// Height of the details pane's "Copy to this computer" button.
    pub const DETAILS_COPY_HEIGHT: Pixels = px(32.);
    /// Height of a button of the Data | Resource switch in the header's meta line.
    pub const QUICK_LOOK_FORK_HEIGHT: Pixels = px(20.);
    /// Width of the Compress sheet.
    pub const COMPRESS_SHEET_WIDTH: Pixels = px(480.);
    /// Width of the unlock sheet.
    pub const UNLOCK_SHEET_WIDTH: Pixels = px(440.);
    /// The unlock sheet's switch: the track, and the thumb that slides on it.
    pub const UNLOCK_SWITCH_WIDTH: Pixels = px(32.);
    pub const UNLOCK_SWITCH_HEIGHT: Pixels = px(18.);
    pub const UNLOCK_SWITCH_THUMB: Pixels = px(12.);
    /// Width of the labels (Name, Format, ...) in the Compress sheet.
    pub const COMPRESS_LABEL_WIDTH: Pixels = px(72.);
    /// Margin between the content well and the panel's edges.
    pub const QUICK_LOOK_WELL_MARGIN: Pixels = px(16.);
    /// Height of a row of the bytes view's grid.
    pub const BYTES_ROW_HEIGHT: Pixels = px(20.);
    /// Type size of the bytes view's grid.
    pub const BYTES_TEXT_SIZE: Pixels = px(12.);
    /// Width of the bytes view's side column.
    pub const BYTES_SIDE_WIDTH: Pixels = px(188.);
    /// Width of the bytes view's minimap strip.
    pub const BYTES_MINIMAP_WIDTH: Pixels = px(14.);
    /// Inner margin around a picture in the Quick Look well.
    pub const QUICK_LOOK_IMAGE_INSET: Pixels = px(24.);
    /// Width of the label column in the media facts under the poster.
    pub const QUICK_LOOK_MEDIA_LABEL: Pixels = px(72.);
    /// Height of the player's control bar.
    pub const MEDIA_CONTROLS_HEIGHT: Pixels = px(44.);
    /// Height of the "Install ffmpeg" notice under a poster.
    pub const MEDIA_NOTICE_HEIGHT: Pixels = px(88.);
    /// A row of the CSV grid (and its header row).
    pub const TABLE_ROW_HEIGHT: Pixels = px(26.);
    /// The row-number column of the CSV grid.
    pub const TABLE_NUMBER_WIDTH: Pixels = px(64.);
    /// Width of one character when sizing a grid column.
    pub const TABLE_CHAR_WIDTH: Pixels = px(7.5);
    /// Gap between pages in the PDF viewer, and its margin around them.
    pub const PDF_PAGE_GAP: Pixels = px(16.);
    /// Height of the PDF viewer's tool row.
    pub const PDF_TOOLBAR_HEIGHT: Pixels = px(36.);
    /// Width of the PDF viewer's Find and password boxes.
    pub const PDF_FIELD_WIDTH: Pixels = px(220.);
    /// Side of the PDF viewer's small buttons.
    pub const PDF_BUTTON: Pixels = px(26.);
    /// The PDF page sidebar: its width when first opened, its limits, and the grip on its edge.
    pub const PDF_SIDEBAR_WIDTH: Pixels = px(168.);
    pub const PDF_SIDEBAR_MIN: Pixels = px(112.);
    pub const PDF_SIDEBAR_MAX: Pixels = px(320.);
    pub const PDF_SIDEBAR_GRIP: Pixels = px(6.);
    /// The page number under a thumbnail.
    pub const PDF_THUMB_LABEL: Pixels = px(18.);
    /// Side of the kind icon an audio file with no cover shows.
    pub const MEDIA_COVER_ICON: Pixels = px(72.);
    /// The play or pause glyph's disc in the player, before it scales.
    pub const MEDIA_FLASH_SIZE: Pixels = px(88.);
    /// Height of the frame-number chip in the player.
    pub const MEDIA_BADGE_HEIGHT: Pixels = px(44.);
    /// One skip chevron (X7 item 1: 1.5x the old 10 by 16), and how far a lit one travels in
    /// the skip direction.
    pub const MEDIA_SKIP_CHEVRON_WIDTH: Pixels = px(15.);
    pub const MEDIA_SKIP_CHEVRON_HEIGHT: Pixels = px(24.);
    pub const MEDIA_SKIP_TRAVEL: f32 = 4.;
    /// Side of a player button.
    pub const MEDIA_BUTTON: Pixels = px(28.);
    /// Side of a player button's icon.
    pub const MEDIA_ICON: Pixels = px(16.);
    /// Thickness of the scrub and volume tracks.
    pub const MEDIA_TRACK: Pixels = px(4.);
    /// A subtitle's type size as a fraction of the picture's height (W13).
    pub const MEDIA_SUBTITLE_HEIGHT: f32 = 0.045;
    /// The smallest subtitle type size.
    pub const MEDIA_SUBTITLE_MIN: Pixels = px(14.);
    /// How far the copies that make a subtitle's outline sit from the letters.
    pub const MEDIA_SUBTITLE_OUTLINE: Pixels = px(1.5);
    /// The gap between a subtitle and the picture's edge.
    pub const MEDIA_SUBTITLE_MARGIN: Pixels = px(28.);
    /// Width of the CC menu.
    pub const MEDIA_SUBTITLE_MENU_WIDTH: Pixels = px(260.);
    /// Side of the knob on a track.
    pub const MEDIA_KNOB: Pixels = px(12.);
    /// Width of the volume track.
    pub const MEDIA_VOLUME_WIDTH: Pixels = px(72.);
    /// Width of the elapsed and total readouts.
    pub const MEDIA_CLOCK_WIDTH: Pixels = px(52.);
    /// How far the pointer must move (pixels) to bring back controls that hid after a pause.
    /// Windows sends a move event with no movement when a window appears under the pointer.
    pub const MEDIA_WAKE_DISTANCE: f32 = 6.;
    /// Volume change of one wheel notch over the volume track (0 to 1).
    pub const MEDIA_VOLUME_WHEEL_STEP: f32 = 0.05;
    /// Width of the indeterminate bar beside "Reading this file".
    pub const BUSY_BAR_WIDTH: Pixels = px(120.);
    /// Height of that bar.
    pub const BUSY_BAR_HEIGHT: Pixels = px(3.);
    /// The moving part of that bar, as a fraction of its width.
    pub const BUSY_BAR_BAND: f32 = 0.38;
    /// A picture is never drawn larger than this multiple of its pixel size.
    pub const QUICK_LOOK_IMAGE_MAX_SCALE: f32 = 2.0;
    /// Lines of text the details pane's preview well shows.
    pub const PEEK_LINES: usize = 12;
    /// Height of one line of text in the details pane's preview well (12 px type).
    pub const PEEK_LINE_HEIGHT: Pixels = px(15.);
    /// Height of the details pane's preview well when it shows text: `PEEK_LINES` lines and
    /// the well's padding.
    pub const PEEK_TEXT_WELL_HEIGHT: Pixels = px(192.);
    /// Width of a theme card's mini preview in Settings.
    pub const THEME_CARD_WIDTH: Pixels = px(112.);
    /// Height of a theme card's mini preview.
    pub const THEME_CARD_PREVIEW_HEIGHT: Pixels = px(44.);
    /// Width of the sidebar strip in that preview.
    pub const THEME_CARD_SIDEBAR: Pixels = px(24.);
    /// Thickness of a text line in that preview.
    pub const THEME_CARD_LINE: Pixels = px(4.);
    /// Thickness of the selected row in that preview.
    pub const THEME_CARD_ROW: Pixels = px(8.);
    /// Thickness of separators and outlines.
    pub const HAIRLINE: Pixels = px(1.);
    /// Width of the search field in the top bar.
    pub const SEARCH_FIELD_WIDTH: Pixels = px(240.);
    /// The most the path field grows to; the free width beyond it stays empty.
    pub const PATH_FIELD_MAX_WIDTH: Pixels = px(480.);
    /// How far a press moves before it drags the window instead of clicking.
    pub const DRAG_THRESHOLD: Pixels = px(4.);
    /// The least the path field is wide while it is edited.
    pub const PATH_FIELD_MIN_WIDTH: Pixels = px(200.);
    /// Horizontal padding inside a filter control.
    pub const FILTER_CONTROL_PADDING: Pixels = px(10.);
    /// Smallest width of a menu.
    pub const MENU_MIN_WIDTH: Pixels = px(220.);
    /// Largest width of a menu.
    pub const MENU_MAX_WIDTH: Pixels = px(360.);
    /// How far a menu rises while it fades in.
    pub const MENU_RISE: Pixels = px(4.);
    /// How far from the window's edge a menu stays.
    pub const MENU_WINDOW_MARGIN: Pixels = px(8.);
    /// Height of one row of a menu.
    pub const MENU_ITEM_HEIGHT: Pixels = px(28.);
    /// Width of the column that holds a menu row's check mark.
    pub const MENU_CHECK_WIDTH: Pixels = px(16.);
    /// Width of a text caret.
    pub const CARET_WIDTH: Pixels = px(2.);
    /// How far a text field keeps its caret from the field's edges when the text is wider than it.
    pub const FIELD_CARET_MARGIN: Pixels = px(12.);
    /// Corner radius of the rename field's tint.
    pub const FIELD_RADIUS: Pixels = px(4.);
    /// Opacity of the rename field's accent tint.
    pub const FIELD_TINT_ALPHA: f32 = 0.10;
    /// Opacity of a text field's selection.
    pub const FIELD_SELECTION_ALPHA: f32 = 0.30;
    /// Most a drag-selection past the edge of a text preview scrolls per pointer move, in pixels.
    pub const SELECT_SCROLL_MAX: f32 = 48.0;

    /// Space under the disk strip's bar labels, before the separator.
    pub const STRIP_PADDING_BOTTOM: Pixels = px(12.);
    /// Gap between the disk name and its size in the disk strip's header.
    pub const STRIP_HEADER_GAP: Pixels = px(10.);
    /// Height of the disk strip's bar.
    pub const STRIP_BAR_HEIGHT: Pixels = px(16.);
    /// Gap between neighbouring segments of the disk strip.
    pub const STRIP_SEGMENT_GAP: Pixels = px(2.);
    /// Radius of the disk strip's outer corners.
    pub const STRIP_RADIUS: Pixels = px(2.);
    /// Narrowest a disk strip segment is drawn, so a tiny partition stays visible and clickable.
    pub const STRIP_SEGMENT_MIN_WIDTH: Pixels = px(4.);
    /// Opacity of a volume's relief fill while its fullness is not known (within the 6 to 100
    /// percent range of `relief`).
    pub const STRIP_FILL_OPACITY: f32 = 0.35;
    /// Extra opacity factor for the volumes of the strip that are not the current one.
    pub const STRIP_DIM_OPACITY: f32 = 0.45;
    /// Narrowest an accent mark for the selected file's extents is drawn on the strip, so a 4 KiB
    /// file on a 2 TB disk is still visible.
    pub const STRIP_MARK_MIN_WIDTH: Pixels = px(2.);
    /// Opacity of an empty region of a volume in the strip's shading: the low end of the 6 to 100
    /// percent range of `relief`.
    pub const STRIP_SHADE_FLOOR: f32 = 0.06;
    /// Number of opacity steps in the strip's shading. Fewer steps merge more neighbouring regions
    /// into one run.
    pub const STRIP_SHADE_LEVELS: u8 = 16;
    /// Slices a volume's allocation map is asked for; each becomes at most one shaded run.
    pub const STRIP_MAP_BUCKETS: usize = 512;
    /// Extents of the selected file closer together than this share of the volume (1 in this
    /// many) are drawn as one mark, which bounds the marks however fragmented the file is.
    pub const STRIP_MARK_MERGE_DENOMINATOR: u64 = 4096;

    /// Height of the storage bar (`r10-everyday.md` 4).
    pub const STORAGE_BAR_HEIGHT: Pixels = px(20.);
    /// Radius of a partition of the storage bar.
    pub const STORAGE_BAR_RADIUS: Pixels = px(6.);
    /// Height of the selection bracket under the bar.
    pub const STORAGE_BRACKET_HEIGHT: Pixels = px(4.);
    /// Height of the two label lines under a partition.
    pub const STORAGE_LABEL_HEIGHT: Pixels = px(34.);
    /// Opacity of a housekeeping item that is shown in the list (`r10-everyday.md` 5.1).
    pub const SYSTEM_ITEM_OPACITY: f32 = 0.55;
    /// Side of a legend chip's tint square.
    pub const STORAGE_CHIP_SWATCH: Pixels = px(8.);
    /// Opacity of the other segments while one is hovered.
    pub const STORAGE_DIM_OPACITY: f32 = 0.4;
    /// Opacity of the kinds of a partition that is not the current one.
    pub const STORAGE_OTHER_OPACITY: f32 = 0.55;
    /// Opacity of `relief` for the system segment.
    pub const STORAGE_SYSTEM_OPACITY: f32 = 0.35;
    /// Opacity of `relief` for used space when the kinds are not known.
    pub const STORAGE_USED_OPACITY: f32 = 0.30;
    /// Stroke and gap of the hatching of free and unreadable space, in pixels.
    pub const STORAGE_HATCH: (f32, f32) = (1.0, 6.0);
    /// Share of the bar the highlight covers while indexing (X6 Z11).
    pub const STORAGE_GLOW_BAND: f32 = 0.15;
    /// Opacity of the accent at the highlight's middle.
    pub const STORAGE_GLOW_OPACITY: f32 = 0.35;
    /// The spinner of a thumbnail being made, and the disc under it (X6 Z7).
    pub const THUMB_SPINNER: Pixels = px(10.);
    /// Space between that spinner and the edge of its disc.
    pub const THUMB_SPINNER_PAD: Pixels = px(2.);
    /// Height of a legend row (Y5 U2).
    pub const STORAGE_LEGEND_ROW: f32 = 22.0;
    /// Width a legend column is planned for.
    pub const STORAGE_LEGEND_COLUMN: f32 = 260.0;
    /// Width of the share column of a legend row.
    pub const STORAGE_LEGEND_SHARE: Pixels = px(72.);
    /// The legend holds at most this many lines.
    pub const STORAGE_LEGEND_LINES: usize = 2;
    /// Average width of a character as a share of the font size, to guess how many chips fit.
    pub const STORAGE_CHAR_WIDTH: f32 = 0.56;
    /// The Properties window opens this wide (`r10-everyday.md` section 7)...
    pub const PROPERTIES_WIDTH: Pixels = px(420.);
    /// ... and this tall,
    pub const PROPERTIES_HEIGHT: Pixels = px(560.);
    /// and cannot be made narrower than this
    pub const PROPERTIES_MIN_WIDTH: Pixels = px(360.);
    /// or shorter than this.
    pub const PROPERTIES_MIN_HEIGHT: Pixels = px(400.);
    /// Least height of the header: the kind tile, the name and the line under it. A long name
    /// wraps and the header grows (X7 item 2).
    pub const PROPERTIES_HEADER_HEIGHT: Pixels = px(96.);
    /// Width of the label column of a Properties row.
    pub const PROPERTIES_LABEL_WIDTH: Pixels = px(120.);
    /// The tick boxes of the permissions editor, the tick inside, and the Allow and Deny columns.
    pub const PERMISSION_BOX: Pixels = px(18.);
    pub const PERMISSION_TICK: Pixels = px(12.);
    pub const PERMISSION_COLUMN: Pixels = px(56.);
    /// Height of the strip that shows a file's pieces, and of a volume's used-space bar.
    pub const PROPERTIES_STRIP_HEIGHT: Pixels = px(12.);
    /// The Transfers window opens this wide (`x9-transfers-write-polish.md` 2.2)...
    pub const TRANSFERS_WIDTH: Pixels = px(460.);
    /// ... and cannot be made narrower than this.
    pub const TRANSFERS_MIN_WIDTH: Pixels = px(360.);
    /// Height of one row of that window.
    pub const TRANSFERS_ROW_HEIGHT: Pixels = px(120.);
    /// Rows it grows to before its list scrolls.
    pub const TRANSFERS_MAX_ROWS: usize = 5;
    /// Height of a row's details when they are open; longer ones scroll.
    pub const TRANSFERS_DETAILS_HEIGHT: Pixels = px(200.);
    /// Thickness of a row's progress bar.
    pub const TRANSFERS_BAR_HEIGHT: Pixels = px(4.);
}

/// Whether the last input was the keyboard. GPUI 0.2.2 has no `:focus-visible`, so a focus ring
/// is drawn only when this is true: a click that focuses a control leaves no ring (X1 0.4).
static KEYBOARD_INPUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True when the last key or click was a key.
pub fn keyboard_input() -> bool {
    KEYBOARD_INPUT.load(std::sync::atomic::Ordering::Relaxed)
}

/// `focus` is the style a control takes while it holds the focus. It applies only after keyboard
/// input, so the ring never shows after a click. Use as
/// `.focus(move |style| theme::keyboard_only(style, |s| s.border_color(ink)))`.
pub fn keyboard_only(
    style: gpui::StyleRefinement,
    ring: impl FnOnce(gpui::StyleRefinement) -> gpui::StyleRefinement,
) -> gpui::StyleRefinement {
    if keyboard_input() { ring(style) } else { style }
}

/// Puts the input tracking on a window's root element: whether the last input was the keyboard or
/// the pointer. A change repaints the window so a ring appears or goes.
pub fn track_input<E: gpui::InteractiveElement>(element: E) -> E {
    use std::sync::atomic::Ordering::Relaxed;
    element
        .capture_key_down(|_, window, _| {
            if !KEYBOARD_INPUT.swap(true, Relaxed) {
                window.refresh();
            }
        })
        .capture_any_mouse_down(|_, window, _| {
            if KEYBOARD_INPUT.swap(false, Relaxed) {
                window.refresh();
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_setting_overrides_the_system() {
        assert_eq!(resolve("day", Appearance::Night), Appearance::Day);
        assert_eq!(resolve("night", Appearance::Day), Appearance::Night);
        assert_eq!(resolve("system", Appearance::Night), Appearance::Night);
        assert_eq!(resolve("junk", Appearance::Day), Appearance::Day);
    }

    #[test]
    fn window_appearance_maps_to_theme_appearance() {
        assert_eq!(Appearance::from(WindowAppearance::Dark), Appearance::Night);
        assert_eq!(
            Appearance::from(WindowAppearance::VibrantDark),
            Appearance::Night
        );
        assert_eq!(Appearance::from(WindowAppearance::Light), Appearance::Day);
        assert_eq!(
            Appearance::from(WindowAppearance::VibrantLight),
            Appearance::Day
        );
    }
}
