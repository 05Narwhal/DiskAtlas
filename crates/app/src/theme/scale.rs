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

//! The redesign's type scale, spacing, radius, size and density tokens (`ui-design.md` 1.3, 1.4)
//! and elevation shadows (1.5).

use gpui::{BoxShadow, FontWeight, Pixels, hsla, point, px};

use super::{Appearance, Colors};

/// Spacing scale: 2, 4, 8, 12, 16, 24, 32, 48.
pub mod space {
    use gpui::{Pixels, px};

    pub const S2: Pixels = px(2.);
    pub const S4: Pixels = px(4.);
    pub const S8: Pixels = px(8.);
    pub const S12: Pixels = px(12.);
    pub const S16: Pixels = px(16.);
    pub const S24: Pixels = px(24.);
    pub const S32: Pixels = px(32.);
    pub const S48: Pixels = px(48.);
}

/// Corner radii, from the active theme's `shape` (`set_shape`). Marks use `radius_small`, rows
/// `radius`, fields `radius` + 2, wells `radius_large`, the sheet `radius_large` + 2; the
/// built-ins give 4, 6, 8, 10 and 12.
pub mod radius {
    use gpui::{Pixels, px};
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    static SMALL: AtomicU32 = AtomicU32::new(4f32.to_bits());
    static MEDIUM: AtomicU32 = AtomicU32::new(6f32.to_bits());
    static LARGE: AtomicU32 = AtomicU32::new(10f32.to_bits());

    /// Makes the theme's three radii the base of every corner.
    pub fn set_shape(small: Pixels, medium: Pixels, large: Pixels) {
        SMALL.store(f32::from(small).to_bits(), Relaxed);
        MEDIUM.store(f32::from(medium).to_bits(), Relaxed);
        LARGE.store(f32::from(large).to_bits(), Relaxed);
    }

    fn get(slot: &AtomicU32, extra: f32) -> Pixels {
        px(f32::from_bits(slot.load(Relaxed)) + extra)
    }

    /// Small marks.
    pub fn mark() -> Pixels {
        get(&SMALL, 0.)
    }
    /// Rows and controls.
    pub fn row() -> Pixels {
        get(&MEDIUM, 0.)
    }
    /// Fields and buttons.
    pub fn field() -> Pixels {
        get(&MEDIUM, 2.)
    }
    /// Wells and popovers.
    pub fn well() -> Pixels {
        get(&LARGE, 0.)
    }
    /// The sheet's corner and the Quick Look content area.
    pub fn sheet() -> Pixels {
        get(&LARGE, 2.)
    }
}

/// Fixed sizes.
pub mod size {
    use gpui::{Pixels, px};

    /// Top bar height.
    pub const TOP_BAR: Pixels = px(48.);
    /// The tab strip row above the top bar (y1 item 14).
    pub const TAB_BAR: Pixels = px(40.);
    /// A tab's width when there is room (Explorer's, y2 item 16).
    pub const TAB_WIDTH: Pixels = px(240.);
    /// The narrowest a tab gets before the strip stops shrinking it.
    pub const TAB_WIDTH_MIN: Pixels = px(96.);
    /// Below this width a tab shows its close button only on hover.
    pub const TAB_NARROW: Pixels = px(120.);
    /// The scroll arrows' width at either end of an overflowing strip.
    pub const TAB_ARROW: Pixels = px(24.);
    /// The window of a tab dragged out of its window (Y2 item 6): the room around the plate and
    /// card for the card's shadow, the card's size and the bar across its top.
    pub const TAB_GHOST_MARGIN: Pixels = px(20.);
    pub const TAB_GHOST_CARD_WIDTH: Pixels = px(220.);
    pub const TAB_GHOST_CARD_HEIGHT: Pixels = px(128.);
    pub const TAB_GHOST_CARD_BAR: Pixels = px(18.);
    pub const TAB_GHOST_ICON: Pixels = px(32.);
    /// Empty drag area kept between the last tab (and the `+`) and the window controls.
    pub const TAB_DRAG_GAP: Pixels = px(48.);
    /// A tab's close button.
    pub const TAB_CLOSE: Pixels = px(20.);
    /// The `+` button's side.
    pub const TAB_NEW: Pixels = px(28.);
    /// Sidebar width (collapsible).
    pub const SIDEBAR: Pixels = px(240.);
    /// Details pane width (collapsible).
    pub const DETAILS: Pixels = px(300.);
    /// Control height.
    pub const CONTROL: Pixels = px(32.);
    /// Widest a tooltip grows before its text wraps.
    pub const TOOLTIP_MAX_WIDTH: Pixels = px(320.);
    /// Height of a button in the command bar.
    pub const BAR_BUTTON: Pixels = px(28.);
    /// What is left of a collapsed command bar or storage header: a strip that reveals it.
    pub const REVEAL_STRIP: Pixels = px(6.);
    /// Width of the modal alert.
    pub const MODAL: Pixels = px(440.);
    /// Width of the modal when it holds a list (the conflict chooser).
    pub const MODAL_WIDE: Pixels = px(720.);
    /// Height of one row of the conflict chooser.
    pub const CHOOSER_ROW: Pixels = px(44.);
    /// Side of the thumbnail in a row of the conflict chooser.
    pub const CHOOSER_THUMB: Pixels = px(32.);
    /// Most rows of the conflict chooser shown before it scrolls.
    pub const CHOOSER_ROWS: usize = 6;
    /// Side of a checkbox.
    pub const CHECKBOX: Pixels = px(16.);
    /// Tallest the modal's Details text grows before it is cut.
    pub const MODAL_DETAILS: Pixels = px(160.);
    /// Control height inside a segmented control.
    pub const CONTROL_SEGMENT: Pixels = px(28.);
}

/// The density setting: it changes row heights and icon sizes only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Density {
    Compact,
    #[default]
    Regular,
    Roomy,
}

/// The list row height of `Density::Regular` and the sidebar row height, from the active theme
/// (`density.row_height`, `density.sidebar_row`), as `f32` bits. Set by `theme::install`.
static ROW_BASE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(30f32.to_bits());
static SIDEBAR_ROW_BASE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(28f32.to_bits());

/// Makes the active theme's row heights the base of [`Density`].
pub fn set_row_bases(row: Pixels, sidebar_row: Pixels) {
    use std::sync::atomic::Ordering::Relaxed;
    ROW_BASE.store(f32::from(row).to_bits(), Relaxed);
    SIDEBAR_ROW_BASE.store(f32::from(sidebar_row).to_bits(), Relaxed);
}

fn base(slot: &std::sync::atomic::AtomicU32) -> f32 {
    f32::from_bits(slot.load(std::sync::atomic::Ordering::Relaxed))
}

impl Density {
    /// Every step, smallest first.
    pub const ALL: [Density; 3] = [Density::Compact, Density::Regular, Density::Roomy];

    /// Height of a list row.
    pub fn row_height(self) -> Pixels {
        let regular = base(&ROW_BASE);
        px(match self {
            Density::Compact => regular - 6.,
            Density::Regular => regular,
            Density::Roomy => regular + 10.,
        })
    }

    /// Height of a sidebar row.
    pub fn sidebar_row_height(self) -> Pixels {
        let regular = base(&SIDEBAR_ROW_BASE);
        px(match self {
            Density::Compact => regular - 4.,
            Density::Regular => regular,
            Density::Roomy => regular + 4.,
        })
    }

    /// Side of the icon, icon tile or thumbnail in a row.
    pub const fn icon_size(self) -> Pixels {
        match self {
            Density::Compact => px(16.),
            Density::Regular => px(24.),
            Density::Roomy => px(32.),
        }
    }
}

/// One role of the type scale. Atkinson Hyperlegible Next, tabular figures where numbers align.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    pub size: Pixels,
    pub weight: FontWeight,
    /// Letter spacing in em (0.06 means +0.06 em).
    pub tracking_em: f32,
}

const fn style(size: f32, weight: f32, tracking_em: f32) -> TextStyle {
    TextStyle {
        size: px(size),
        weight: FontWeight(weight),
        tracking_em,
    }
}

/// The type scale. No all-caps labels anywhere.
pub mod text {
    use super::{TextStyle, style};

    /// Disk view title, empty-state heads: 22 / 700, -0.01 em.
    pub const DISPLAY: TextStyle = style(22., 700., -0.01);
    /// Volume title above the list: 20 / 700.
    pub const TITLE: TextStyle = style(20., 700., 0.);
    /// Quick Look file name, details-pane name, section heads: 15 / 700.
    pub const HEADING: TextStyle = style(15., 700., 0.);
    /// Rows, buttons, most text: 13 / 400.
    pub const BODY: TextStyle = style(13., 400., 0.);
    /// Secondary columns, captions: 12 / 400.
    pub const SMALL: TextStyle = style(12., 400., 0.);
    /// Sidebar group labels: 12 / 700.
    pub const SMALL_BOLD: TextStyle = style(12., 700., 0.);
    /// Space-map region names: 11 / 700, +0.06 em. Water names are set in italic.
    pub const MAP_LABEL: TextStyle = style(11., 700., 0.06);
    /// Bytes view (Atkinson Hyperlegible Mono): 12 / 400.
    pub const MONO: TextStyle = style(12., 400., 0.);
}

/// Shadows for the elevation levels of 1.5, ready for `Styled::shadow`. Level 0 is `chrome` and
/// level 3 is the operating system's, so neither has shadows here.
pub mod elevation {
    use super::*;

    fn ring(color: gpui::Hsla) -> BoxShadow {
        BoxShadow {
            color,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
        }
    }

    /// Level 1, the sheet: a one-pixel outline, and by day a faint drop shadow.
    pub fn sheet(appearance: Appearance, colors: &Colors) -> Vec<BoxShadow> {
        let mut shadows = vec![ring(colors.sheet_edge)];
        if appearance == Appearance::Day {
            shadows.push(BoxShadow {
                // rgba(20, 32, 29, .06)
                color: hsla(165. / 360., 0.23, 0.1, 0.06),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
            });
        }
        shadows
    }

    /// Level 2, popovers, menus, filter menus and toasts: the `line` outline and a soft drop.
    pub fn popover(appearance: Appearance, colors: &Colors) -> Vec<BoxShadow> {
        let drop = match appearance {
            // rgba(20, 32, 29, .14)
            Appearance::Day => hsla(165. / 360., 0.23, 0.1, 0.14),
            // rgba(0, 0, 0, .35)
            Appearance::Night => hsla(0., 0., 0., 0.35),
        };
        vec![
            ring(colors.line),
            BoxShadow {
                color: drop,
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn density_steps_match_the_doc() {
        assert_eq!(Density::default(), Density::Regular);
        let rows = Density::ALL.map(|d| f32::from(d.row_height()));
        assert_eq!(rows, [24., 30., 40.]);
        let sidebar = Density::ALL.map(|d| f32::from(d.sidebar_row_height()));
        assert_eq!(sidebar, [24., 28., 32.]);
        let icons = Density::ALL.map(|d| f32::from(d.icon_size()));
        assert_eq!(icons, [16., 24., 32.]);
    }

    #[test]
    fn spacing_is_the_documented_scale() {
        let scale = [
            space::S2,
            space::S4,
            space::S8,
            space::S12,
            space::S16,
            space::S24,
            space::S32,
            space::S48,
        ]
        .map(f32::from);
        assert_eq!(scale, [2., 4., 8., 12., 16., 24., 32., 48.]);
    }

    #[test]
    fn sizes_match_the_doc() {
        assert_eq!(f32::from(size::TOP_BAR), 48.);
        assert_eq!(f32::from(size::SIDEBAR), 240.);
        assert_eq!(f32::from(size::DETAILS), 300.);
        assert_eq!(f32::from(size::CONTROL), 32.);
        assert_eq!(f32::from(size::CONTROL_SEGMENT), 28.);
    }

    #[test]
    fn elevation_levels_have_the_documented_layers() {
        let (day, night) = (Colors::day(), Colors::night());
        assert_eq!(elevation::sheet(Appearance::Day, &day).len(), 2);
        assert_eq!(elevation::sheet(Appearance::Night, &night).len(), 1);
        assert_eq!(elevation::popover(Appearance::Day, &day).len(), 2);
        assert_eq!(elevation::popover(Appearance::Night, &night).len(), 2);
    }
}
