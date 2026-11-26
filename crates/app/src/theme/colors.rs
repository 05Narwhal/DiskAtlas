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

//! The color tokens of the interface, one palette for day and one for night.
//!
//! The values are the "Color" table in `ui-design.md` (1.2). All text pairs meet
//! 4.5:1 contrast; keep it that way when adding a token (a test checks it).

use gpui::{Hsla, Rgba, rgb};

use super::glyphs::Glyph;

/// Every color the interface may use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    /// Behind floating windows in mockups only.
    pub desk: Hsla,
    /// Window material: top bar, sidebar.
    pub chrome: Hsla,
    /// Content panel.
    pub sheet: Hsla,
    /// Popovers, menus, the selected segment of a segmented control.
    pub raised: Hsla,
    /// Search field, segmented-control track.
    pub field: Hsla,
    /// Hover, current sidebar row.
    pub hover: Hsla,
    /// Preview wells.
    pub well: Hsla,
    /// Disk strip background, bar tracks.
    pub track: Hsla,
    /// Separators.
    pub line: Hsla,
    /// Text, filled button.
    pub ink: Hsla,
    /// Secondary text.
    pub ink2: Hsla,
    /// Labels, hints.
    pub ink3: Hsla,
    /// Selected row fill.
    pub mark: Hsla,
    /// Text on `mark`.
    pub on_mark: Hsla,
    /// Overprint lines and dots: file pieces, current volume, the selected region.
    pub pin: Hsla,
    /// Disk strip occupancy shading, drawn at 4 to 80 percent.
    pub relief: Hsla,
    /// Free space hatching, fill.
    pub water: Hsla,
    /// Free space hatching, line.
    pub water_line: Hsla,
    pub log_error: Hsla,
    pub log_warn: Hsla,
    pub log_info: Hsla,
    pub log_debug: Hsla,
    pub log_trace: Hsla,
    /// The sheet's one-pixel outline at elevation 1 (`line` by day, `#22303A` by night).
    pub sheet_edge: Hsla,
    /// Close caption button under the pointer: the one fixed system red, the same in both themes.
    pub caption_close_hover: Hsla,
    /// Tint per kind glyph, indexed by `Glyph`; read through [`Colors::tint`].
    kind_tints: [Hsla; 12],
    /// Alpha of a kind's wash: 12 percent by day, 13 by night.
    wash_alpha: f32,
}

/// The hex values of one palette.
struct Palette {
    desk: u32,
    chrome: u32,
    sheet: u32,
    raised: u32,
    field: u32,
    hover: u32,
    well: u32,
    track: u32,
    line: u32,
    ink: u32,
    ink2: u32,
    ink3: u32,
    mark: u32,
    pin: u32,
    relief: u32,
    water: u32,
    water_line: u32,
    log_error: u32,
    log_warn: u32,
    log_info: u32,
    log_debug: u32,
    log_trace: u32,
    sheet_edge: u32,
    /// In `Glyph::ALL` order.
    kinds: [u32; 12],
    wash_alpha: f32,
}

const DAY: Palette = Palette {
    desk: 0xC9D2CF,
    chrome: 0xE4EAE8,
    sheet: 0xFAFBFA,
    raised: 0xFFFFFF,
    field: 0xD9E1DE,
    hover: 0xEBF0EE,
    well: 0xEEF2F0,
    track: 0xE8EDEB,
    line: 0xD5DDDA,
    ink: 0x15201D,
    ink2: 0x46534F,
    ink3: 0x5E6B67,
    mark: 0x2456B8,
    pin: 0x2456B8,
    relief: 0x2B3532,
    water: 0xDCEAEF,
    water_line: 0xA9C7D3,
    log_error: 0xB3261E,
    log_warn: 0x8A5A00,
    log_info: 0x44505A,
    log_debug: 0x6B7780,
    log_trace: 0x7A858C,
    sheet_edge: 0xD5DDDA,
    // Folder, Document, Picture, Audio, Movie, Code, Archive, Application, 3D model, Font,
    // Disk image, Other.
    kinds: [
        0x4E7487, 0x2F6DA8, 0x2C7D5F, 0x7A5BB0, 0xB5582F, 0x8A6D12, 0x7D5F45, 0x4A55B8, 0x127C8A,
        0x6B6158, 0x556B2F, 0x66726F,
    ],
    wash_alpha: 0.12,
};

const NIGHT: Palette = Palette {
    desk: 0x0B1113,
    chrome: 0x121A1C,
    sheet: 0x172124,
    raised: 0x24323A,
    field: 0x1C272A,
    hover: 0x243236,
    well: 0x101719,
    track: 0x1F2B2F,
    line: 0x2D3C40,
    ink: 0xE4ECE9,
    ink2: 0xAEBBB7,
    ink3: 0x8D9C98,
    mark: 0x3468CE,
    pin: 0x7FA6F0,
    relief: 0xC9D6D2,
    water: 0x183039,
    water_line: 0x26495A,
    log_error: 0xFF8A80,
    log_warn: 0xE6B450,
    log_info: 0xA9B8C2,
    log_debug: 0x8697A3,
    log_trace: 0x6F808C,
    sheet_edge: 0x22303A,
    kinds: [
        0x8EB4C6, 0x7FB0E3, 0x6FC3A0, 0xB79BE6, 0xEB9A72, 0xD9B65A, 0xC4A285, 0x9AA3F0, 0x5CC6D3,
        0xBFB3A6, 0xA8BF7A, 0xA7B2AF,
    ],
    wash_alpha: 0.13,
};

/// One choice of the Accent colour setting: `mark` and `pin` of the built-in themes. By day the
/// two are the same colour.
struct Accent {
    id: &'static str,
    day: u32,
    night_mark: u32,
    night_pin: u32,
}

/// The first is the default and the colour the palettes hold.
const ACCENTS: [Accent; 3] = [
    Accent {
        id: "blue",
        day: 0x2456B8,
        night_mark: 0x3468CE,
        night_pin: 0x7FA6F0,
    },
    Accent {
        id: "teal",
        day: 0x0B6B6B,
        night_mark: 0x118080,
        night_pin: 0x4FD1C5,
    },
    Accent {
        id: "indigo",
        day: 0x4338B5,
        night_mark: 0x6A5CE0,
        night_pin: 0xA39CF7,
    },
];

/// Relative luminance of a colour (WCAG), alpha ignored.
fn luminance(hsla: Hsla) -> f32 {
    let c = Rgba::from(hsla);
    let lin = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG contrast ratio of two colours, alpha ignored.
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `from` moved `t` (0 to 1) of the way to `to`, in RGB, alpha included.
pub fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (a, b) = (Rgba::from(from), Rgba::from(to));
    let t = t.clamp(0., 1.);
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    Rgba {
        r: lerp(a.r, b.r),
        g: lerp(a.g, b.g),
        b: lerp(a.b, b.b),
        a: lerp(a.a, b.a),
    }
    .into()
}

/// The colour of a Finder label, 1 to 7 (`r10-everyday.md` 5.4). Fixed data colours, the same in
/// both themes: a label means a colour, not a surface. Violet is `#8E5BD9` so it reads apart
/// from the overprint accent. `None` for 0 and for anything above 7.
pub fn label_colour(label: u8) -> Option<Hsla> {
    let hex = match label {
        1 => 0x9A9A9A, // Gray
        2 => 0x4CAF50, // Green
        3 => 0x8E5BD9, // Purple
        4 => 0x3B82F6, // Blue
        5 => 0xEAB308, // Yellow
        6 => 0xE5484D, // Red
        7 => 0xF08A24, // Orange
        _ => return None,
    };
    Some(rgb(hex).into())
}

impl Colors {
    fn from_palette(p: &Palette) -> Self {
        let c = |hex: u32| -> Hsla { rgb(hex).into() };
        Self {
            desk: c(p.desk),
            chrome: c(p.chrome),
            sheet: c(p.sheet),
            raised: c(p.raised),
            field: c(p.field),
            hover: c(p.hover),
            well: c(p.well),
            track: c(p.track),
            line: c(p.line),
            ink: c(p.ink),
            ink2: c(p.ink2),
            ink3: c(p.ink3),
            mark: c(p.mark),
            on_mark: c(0xFFFFFF),
            pin: c(p.pin),
            relief: c(p.relief),
            water: c(p.water),
            water_line: c(p.water_line),
            log_error: c(p.log_error),
            log_warn: c(p.log_warn),
            log_info: c(p.log_info),
            log_debug: c(p.log_debug),
            log_trace: c(p.log_trace),
            sheet_edge: c(p.sheet_edge),
            caption_close_hover: c(0xC42B1C),
            kind_tints: p.kinds.map(c),
            wash_alpha: p.wash_alpha,
        }
    }

    /// The day palette.
    pub fn day() -> Self {
        Self::from_palette(&DAY)
    }

    /// The night palette.
    pub fn night() -> Self {
        Self::from_palette(&NIGHT)
    }

    /// The key of a kind's tint in a theme file's `[colors]` table: the name of its icon file,
    /// `kind_folder`, `kind_model`, `kind_disk_image`, ...
    pub fn kind_key(glyph: Glyph) -> &'static str {
        glyph
            .path()
            .strip_prefix("icons/")
            .and_then(|name| name.strip_suffix(".svg"))
            .unwrap_or("kind_other")
    }

    /// Sets the colour a theme file's `[colors]` key names. `false` when the key is unknown.
    pub fn set(&mut self, key: &str, colour: Hsla) -> bool {
        let slot = match key {
            "desk" => &mut self.desk,
            "chrome" => &mut self.chrome,
            "sheet" => &mut self.sheet,
            "raised" => &mut self.raised,
            "field" => &mut self.field,
            "hover" => &mut self.hover,
            "well" => &mut self.well,
            "track" => &mut self.track,
            "line" => &mut self.line,
            "ink" => &mut self.ink,
            "ink2" => &mut self.ink2,
            "ink3" => &mut self.ink3,
            "mark" => &mut self.mark,
            "on_mark" => &mut self.on_mark,
            "pin" => &mut self.pin,
            "relief" => &mut self.relief,
            "water" => &mut self.water,
            "water_line" => &mut self.water_line,
            "log_error" => &mut self.log_error,
            "log_warn" => &mut self.log_warn,
            "log_info" => &mut self.log_info,
            "log_debug" => &mut self.log_debug,
            "log_trace" => &mut self.log_trace,
            "sheet_edge" => &mut self.sheet_edge,
            "caption_close_hover" => &mut self.caption_close_hover,
            _ => {
                let Some(glyph) = Glyph::ALL
                    .into_iter()
                    .find(|glyph| Self::kind_key(*glyph) == key)
                else {
                    return false;
                };
                &mut self.kind_tints[glyph as usize]
            }
        };
        *slot = colour;
        true
    }

    /// This palette moved `t` (0 to 1) of the way to `other`: the frame of a theme cross-fade.
    pub fn mixed(&self, other: &Colors, t: f32) -> Colors {
        let m = |a: Hsla, b: Hsla| mix(a, b, t);
        let mut kind_tints = self.kind_tints;
        for (slot, to) in kind_tints.iter_mut().zip(other.kind_tints) {
            *slot = m(*slot, to);
        }
        Colors {
            desk: m(self.desk, other.desk),
            chrome: m(self.chrome, other.chrome),
            sheet: m(self.sheet, other.sheet),
            raised: m(self.raised, other.raised),
            field: m(self.field, other.field),
            hover: m(self.hover, other.hover),
            well: m(self.well, other.well),
            track: m(self.track, other.track),
            line: m(self.line, other.line),
            ink: m(self.ink, other.ink),
            ink2: m(self.ink2, other.ink2),
            ink3: m(self.ink3, other.ink3),
            mark: m(self.mark, other.mark),
            on_mark: m(self.on_mark, other.on_mark),
            pin: m(self.pin, other.pin),
            relief: m(self.relief, other.relief),
            water: m(self.water, other.water),
            water_line: m(self.water_line, other.water_line),
            log_error: m(self.log_error, other.log_error),
            log_warn: m(self.log_warn, other.log_warn),
            log_info: m(self.log_info, other.log_info),
            log_debug: m(self.log_debug, other.log_debug),
            log_trace: m(self.log_trace, other.log_trace),
            sheet_edge: m(self.sheet_edge, other.sheet_edge),
            caption_close_hover: m(self.caption_close_hover, other.caption_close_hover),
            kind_tints,
            wash_alpha: self.wash_alpha + (other.wash_alpha - self.wash_alpha) * t.clamp(0., 1.),
        }
    }

    /// Puts the accent `id` (`blue`, `teal`, `indigo`) in `mark` and `pin`, in the form for a
    /// dark or a light surface. An unknown id gives the default.
    pub fn set_accent(&mut self, id: &str, night: bool) {
        let accent = ACCENTS.iter().find(|a| a.id == id).unwrap_or(&ACCENTS[0]);
        let (mark, pin) = if night {
            (accent.night_mark, accent.night_pin)
        } else {
            (accent.day, accent.day)
        };
        self.mark = rgb(mark).into();
        self.pin = rgb(pin).into();
    }

    /// Sets the alpha of a kind's wash (`wash_alpha`), clamped to 0 to 1.
    pub fn set_wash_alpha(&mut self, alpha: f32) {
        self.wash_alpha = alpha.clamp(0., 1.);
    }

    /// The tint of a kind: its glyph color, also fine as text on `sheet`.
    pub fn tint(&self, glyph: Glyph) -> Hsla {
        self.kind_tints[glyph as usize]
    }

    /// The wash of a kind (icon tile, space-map fill): its tint at 12 percent (day) or 13
    /// percent (night) alpha.
    pub fn wash(&self, glyph: Glyph) -> Hsla {
        self.tint(glyph).alpha(self.wash_alpha)
    }

    /// Black, the same in both themes: what a full screen picture does not fill (W10).
    pub fn stage(&self) -> Hsla {
        rgb(0x000000).into()
    }

    /// The glass scrim of the full screen top bar: black fading from `alpha` at the top edge
    /// to nothing (W10). Light content on it does not follow the theme: use `on_mark`.
    pub fn scrim(&self, alpha: f32) -> Hsla {
        self.stage().alpha(alpha)
    }

    /// One layer of the soft shadow under light marks drawn straight on a picture with no
    /// shape behind them (the skip chevrons): a few offset copies of the mark in this colour.
    pub fn media_shadow(&self) -> Hsla {
        self.stage().alpha(0.22)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_differ_and_share_only_on_mark() {
        let (day, night) = (Colors::day(), Colors::night());
        assert_ne!(day.chrome, night.chrome);
        assert_ne!(day.mark, night.mark);
        assert_eq!(day.on_mark, night.on_mark);
    }

    #[test]
    fn contrast_matches_the_documented_figures() {
        let (day, night) = (Colors::day(), Colors::night());
        let near = |got: f32, want: f32| assert!((got - want).abs() < 0.06, "{got} vs {want}");
        near(contrast(day.ink, day.sheet), 16.1);
        near(contrast(night.ink, night.sheet), 13.7);
        near(contrast(day.ink2, day.sheet), 7.8);
        near(contrast(night.ink2, night.sheet), 8.3);
        near(contrast(day.ink3, day.sheet), 5.4);
        near(contrast(night.ink3, night.sheet), 5.7);
        near(contrast(day.ink3, day.chrome), 4.6);
        near(contrast(night.ink3, night.hover), 4.6);
        near(contrast(day.on_mark, day.mark), 6.8);
        near(contrast(night.on_mark, night.mark), 5.2);
        near(contrast(night.pin, night.sheet), 6.7);
    }

    #[test]
    fn every_text_pair_meets_4_5_to_1() {
        for (name, c) in [("day", Colors::day()), ("night", Colors::night())] {
            let mut pairs = vec![("on_mark/mark", c.on_mark, c.mark)];
            for (label, ink) in [("ink", c.ink), ("ink2", c.ink2), ("ink3", c.ink3)] {
                for ground in [c.sheet, c.chrome, c.hover] {
                    pairs.push((label, ink, ground));
                }
            }
            pairs.push(("pin/sheet", c.pin, c.sheet));
            for glyph in Glyph::ALL {
                pairs.push((glyph.label(), c.tint(glyph), c.sheet));
            }
            for (label, fg, bg) in pairs {
                let ratio = contrast(fg, bg);
                assert!(ratio >= 4.5, "{name}: {label} is {ratio:.2}:1");
            }
        }
    }

    #[test]
    fn every_accent_is_readable_and_blue_is_the_default() {
        for (night, base) in [(false, Colors::day()), (true, Colors::night())] {
            let mut unknown = base;
            unknown.set_accent("no such accent", night);
            assert_eq!(unknown, base);
            for accent in &ACCENTS {
                let mut c = base;
                c.set_accent(accent.id, night);
                let text = contrast(c.on_mark, c.mark);
                assert!(text >= 4.5, "{} on_mark: {text:.2}", accent.id);
                for ground in [c.sheet, c.chrome, c.desk] {
                    let ratio = contrast(c.mark, ground);
                    assert!(ratio >= 3.0, "{} mark: {ratio:.2}", accent.id);
                }
                for ground in [c.sheet, c.chrome] {
                    let ratio = contrast(c.pin, ground);
                    assert!(ratio >= 4.5, "{} pin: {ratio:.2}", accent.id);
                }
            }
        }
    }

    #[test]
    fn wash_is_the_tint_at_a_low_alpha() {
        let (day, night) = (Colors::day(), Colors::night());
        assert!((day.wash(Glyph::Folder).a - 0.12).abs() < 1e-6);
        assert!((night.wash(Glyph::Folder).a - 0.13).abs() < 1e-6);
        assert_eq!(day.wash(Glyph::Font).h, day.tint(Glyph::Font).h);
    }
}
