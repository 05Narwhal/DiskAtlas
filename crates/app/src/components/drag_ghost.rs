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

//! What the path field accepts (`x1-explorer-parity.md` 3.4), as pure functions: text in, a

//! The ghost that follows the pointer while rows are dragged (`x1-explorer-parity.md` 3.7): the
//! first item's icon and name, with a count badge when more than one travels.
//!
//! Outside the window the OS draws the drag, so the same ghost is also painted into a bitmap
//! ([`picture`], spec x8 §3, A3) that the shell shows under the pointer.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use gpui::{
    App, Context, Hsla, IntoElement, Render, Rgba, SharedString, Window, div, prelude::*, svg,
};
use resvg::tiny_skia;
use resvg::usvg;

use crate::state::drag_flight::{self, Flight, Spread, SpreadIcon, SpreadKind};
use crate::theme::fonts;
use crate::theme::motion;
use crate::theme::scale::{elevation, radius, space, text};
use crate::theme::{Glyph, Theme, metrics};

/// The ghost's widest, border included.
const MAX_WIDTH: f32 = 260.;
/// How opaque the ghost is drawn.
const OPACITY: f32 = 0.92;
/// GPUI's default line height, as a share of the font size (`gpui::phi`).
const LINE_HEIGHT: f32 = 1.618_034;
/// Outside the window the ghost sits this far right of the pointer, clear of the arrow.
const POINTER_GAP: f32 = 16.;
/// Longest name considered, in characters (a host name has at most 255 UTF-16 units).
const MAX_NAME: usize = 256;

pub struct DragGhost {
    pub name: SharedString,
    pub glyph: Glyph,
    pub count: usize,
    /// The gather of a drag of rows (Y2 item 28); `None` draws the plain card at the grab.
    flight: Option<Flight>,
    /// The pointer when the ghost was last drawn, window pixels: where the stack was released.
    last_pointer: (f32, f32),
}

impl DragGhost {
    /// A ghost that only follows the pointer (a pin or a section being reordered).
    pub fn plain(name: SharedString, glyph: Glyph, count: usize) -> Self {
        Self {
            name,
            glyph,
            count,
            flight: None,
            last_pointer: (0., 0.),
        }
    }

    /// The ghost of a drag of rows, with its gather. Its release plays the spread (or nothing,
    /// when the drag went to the OS or motion is reduced).
    pub fn rows(
        name: SharedString,
        glyph: Glyph,
        count: usize,
        flight: Option<Flight>,
        cx: &mut App,
    ) -> gpui::Entity<Self> {
        drag_flight::clear_handed();
        let ghost = cx.new(|_| Self {
            flight,
            ..Self::plain(name, glyph, count)
        });
        cx.observe_release(&ghost, |ghost, cx| ghost.released(cx))
            .detach();
        ghost
    }

    /// The drag ended in this window: sets the spread for the explorer to draw.
    fn released(&mut self, cx: &mut App) {
        let Some(flight) = self.flight.take() else {
            return;
        };
        if drag_flight::take_handed() || motion::reduced(cx) {
            return;
        }
        let kind = if drag_flight::drops() != flight.drops {
            SpreadKind::Drop
        } else {
            SpreadKind::Cancel
        };
        let pointer = self.last_pointer;
        let slot = icon_slot(pointer);
        let icons = flight
            .flyers
            .iter()
            .map(|flyer| SpreadIcon {
                glyph: flyer.glyph,
                from: slot,
                to: match kind {
                    SpreadKind::Drop => pointer,
                    SpreadKind::Cancel => flyer.from,
                },
            })
            .collect();
        cx.set_global(Spread {
            start: Instant::now(),
            window: flight.window,
            kind,
            icons,
            name: self.name.clone(),
            count: self.count,
            pointer,
        });
        cx.refresh_windows();
    }
}

/// Height of the card, border and padding included.
fn card_height() -> f32 {
    2. + 2. * f32::from(space::S4) + f32::from(text::BODY.size) * LINE_HEIGHT
}

/// Where the front card's top left sits relative to the pointer: right of it, centred on it.
pub fn card_offset() -> (f32, f32) {
    (POINTER_GAP, -card_height() / 2.)
}

/// Window position of the front icon of the settled stack, for a pointer at `pointer`.
pub fn icon_slot(pointer: (f32, f32)) -> (f32, f32) {
    let (dx, dy) = card_offset();
    let line = f32::from(text::BODY.size) * LINE_HEIGHT;
    (
        pointer.0 + dx + 1. + f32::from(space::S8),
        pointer.1 + dy + 1. + f32::from(space::S4) + (line - f32::from(metrics::ICON)) / 2.,
    )
}

/// The card with the cards behind it, without its icon (the icon flies: [`icon`]), at `alpha`.
/// Its position is the caller's.
pub fn stack(name: &SharedString, count: usize, alpha: f32, theme: &Theme) -> gpui::Div {
    let colors = theme.colors;
    let mut wrapper = div().relative().opacity(alpha);
    for k in (1..drag_flight::stack_depth(count)).rev() {
        let shift = gpui::px(drag_flight::STACK_STEP * k as f32);
        wrapper = wrapper.child(
            div()
                .absolute()
                .top(shift)
                .left(shift)
                .size_full()
                .rounded(radius::row())
                .bg(colors.raised)
                .border_1()
                .border_color(colors.line),
        );
    }
    wrapper.child(
        div()
            .flex()
            .items_center()
            .gap(space::S8)
            .px(space::S8)
            .py(space::S4)
            .max_w(gpui::px(MAX_WIDTH))
            .rounded(radius::row())
            .bg(colors.raised)
            .border_1()
            .border_color(colors.line)
            .shadow(elevation::popover(theme.appearance, &colors))
            .opacity(OPACITY)
            .child(div().flex_none().size(metrics::ICON))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(colors.ink)
                    .child(name.clone()),
            )
            .when(count > 1, |card| {
                card.child(
                    div()
                        .flex_none()
                        .px(space::S4)
                        .rounded_full()
                        .bg(colors.mark)
                        .text_color(colors.on_mark)
                        .child(count.to_string()),
                )
            }),
    )
}

/// A flying icon at `at` (the parent's coordinates), scaled about its centre, at `alpha`.
pub fn icon(glyph: Glyph, at: (f32, f32), scale: f32, alpha: f32, theme: &Theme) -> gpui::Div {
    let size = f32::from(metrics::ICON) * scale;
    let inset = (f32::from(metrics::ICON) - size) / 2.;
    div()
        .absolute()
        .left(gpui::px(at.0 + inset))
        .top(gpui::px(at.1 + inset))
        .size(gpui::px(size))
        .opacity(alpha)
        .child(
            svg()
                .path(glyph.path())
                .size_full()
                .text_color(theme.colors.tint(glyph)),
        )
}

impl Render for DragGhost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let colors = theme.colors;
        let pointer = window.mouse_position();
        self.last_pointer = (f32::from(pointer.x), f32::from(pointer.y));
        if let Some(flight) = self
            .flight
            .as_ref()
            .filter(|flight| flight.window == window.window_handle().window_id())
        {
            let reduced = motion::reduced(cx);
            let elapsed = flight.start.elapsed();
            if !drag_flight::finished(elapsed, flight.flyers.len(), reduced) {
                window.request_animation_frame();
            }
            let (offset_x, offset_y) = flight.cursor_offset;
            // Placed relative to the ghost's origin: the pointer minus the grab offset.
            let origin = (
                self.last_pointer.0 - offset_x,
                self.last_pointer.1 - offset_y,
            );
            let slot = icon_slot(self.last_pointer);
            let settled = (slot.0 - origin.0, slot.1 - origin.1);
            let (card_dx, card_dy) = card_offset();
            let lead = drag_flight::progress(elapsed, 0, reduced);
            let mut root = div().relative().child(
                stack(&self.name, self.count, lead, theme)
                    .absolute()
                    .left(gpui::px(offset_x + card_dx))
                    .top(gpui::px(offset_y + card_dy)),
            );
            for (index, flyer) in flight.flyers.iter().enumerate() {
                let t = drag_flight::progress(elapsed, index, reduced);
                let from = (flyer.from.0 - origin.0, flyer.from.1 - origin.1);
                let at = (
                    from.0 + (settled.0 - from.0) * t,
                    from.1 + (settled.1 - from.1) * t,
                );
                // The others melt into the front card over the last of their flight.
                let alpha = if index == 0 {
                    1.
                } else {
                    (1. - (t - 0.6) / 0.4).clamp(0., 1.)
                };
                root = root.child(icon(flyer.glyph, at, 1., alpha, theme));
            }
            return root.into_any_element();
        }
        div()
            .flex()
            .items_center()
            .gap(space::S8)
            .px(space::S8)
            .py(space::S4)
            .max_w(gpui::px(MAX_WIDTH))
            .rounded(radius::row())
            .bg(colors.raised)
            .border_1()
            .border_color(colors.line)
            .shadow(elevation::popover(theme.appearance, &colors))
            .opacity(OPACITY)
            .child(
                svg()
                    .path(self.glyph.path())
                    .flex_none()
                    .size(metrics::ICON)
                    .text_color(colors.tint(self.glyph)),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(colors.ink)
                    .child(self.name.clone()),
            )
            .when(self.count > 1, |ghost| {
                ghost.child(
                    div()
                        .flex_none()
                        .px(space::S4)
                        .rounded_full()
                        .bg(colors.mark)
                        .text_color(colors.on_mark)
                        .child(self.count.to_string()),
                )
            })
            .into_any_element()
    }
}

/// Everything [`picture`] needs, read from the theme on the UI thread when a drag leaves the
/// window, so the painting itself can run on the background executor.
#[derive(Clone)]
pub struct Look {
    name: String,
    count: usize,
    /// The glyph's SVG (the theme's override, else the embedded one).
    glyph: Option<Arc<[u8]>>,
    card: Rgba,
    edge: Rgba,
    ink: Rgba,
    tint: Rgba,
    badge: Rgba,
    on_badge: Rgba,
    shadow: Option<gpui::BoxShadow>,
    radius: f32,
    /// Device pixels per logical pixel.
    scale: f32,
}

impl Look {
    pub fn new(name: &str, glyph: Glyph, count: usize, window: &Window, cx: &App) -> Look {
        use gpui::AssetSource as _;
        let theme = Theme::get(cx);
        let colors = &theme.colors;
        let svg = crate::assets::Assets
            .load(glyph.path())
            .ok()
            .flatten()
            .map(|bytes| Arc::from(bytes.as_ref()));
        // The popover's last shadow is its drop; the first is the `line` ring, drawn as the edge.
        let shadow = elevation::popover(theme.appearance, colors).pop();
        let rgba = |color: Hsla| Rgba::from(color);
        Look {
            name: name.chars().take(MAX_NAME).collect(),
            count,
            glyph: svg,
            card: rgba(colors.raised),
            edge: rgba(colors.line),
            ink: rgba(colors.ink),
            tint: rgba(colors.tint(glyph)),
            badge: rgba(colors.mark),
            on_badge: rgba(colors.on_mark),
            shadow,
            radius: f32::from(radius::row()),
            scale: window.scale_factor().clamp(0.5, 4.),
        }
    }
}

/// The ghost painted for the OS drag: premultiplied BGRA, top-down rows, `width * 4` bytes each.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    /// The pixel that sits under the pointer.
    pub pointer: (i32, i32),
}

/// Paints the ghost as [`DragGhost`] lays it out, with its shadow, for the OS drag image. A few
/// milliseconds (the font is set up once per run): call it off the UI thread.
pub fn picture(look: &Look) -> Option<Picture> {
    let size = f32::from(text::BODY.size);
    let line = size * LINE_HEIGHT;
    let (pad_x, pad_y, gap) = (
        f32::from(space::S8),
        f32::from(space::S4),
        f32::from(space::S8),
    );
    let icon = f32::from(metrics::ICON);
    let border = 1.;

    let badge = (look.count > 1).then(|| look.count.to_string());
    let badge_text_w = badge.as_deref().map_or(0., |t| measure(t, size));
    let badge_w = badge_text_w + 2. * f32::from(space::S4);
    let badge_part = if badge.is_some() { gap + badge_w } else { 0. };
    let room = (MAX_WIDTH - 2. * border - 2. * pad_x - icon - gap - badge_part).max(0.);
    let name = fit(&look.name, size, room);
    let name_w = measure(&name, size).min(room);

    let card_w = 2. * border + 2. * pad_x + icon + gap + name_w + badge_part;
    let card_h = 2. * border + 2. * pad_y + line;
    let (dx, dy, blur, shadow_color) = look.shadow.as_ref().map_or((0., 0., 0., None), |s| {
        (
            f32::from(s.offset.x),
            f32::from(s.offset.y),
            f32::from(s.blur_radius),
            Some(Rgba::from(s.color)),
        )
    });
    // Room for the blur on every side, and for the pointer on the left.
    let left = blur.max(POINTER_GAP);
    let top = (blur - dy).max(0.);
    // The cards behind the front one peek out right and down, as in the window.
    let behind = drag_flight::stack_depth(look.count) - 1;
    let spread = behind as f32 * drag_flight::STACK_STEP;
    let width = left + card_w + blur.max(spread) + dx.max(0.);
    let height = top + card_h + blur.max(spread) + dy.max(0.);

    let mut svg = String::with_capacity(2048);
    svg.push_str(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {width} {height}">"#,
        w = (width * look.scale).ceil(),
        h = (height * look.scale).ceil(),
    ));
    if let Some(color) = shadow_color {
        svg.push_str(&format!(
            r#"<defs><filter id="s" filterUnits="userSpaceOnUse" x="0" y="0" width="{width}" height="{height}"><feDropShadow dx="{dx}" dy="{dy}" stdDeviation="{d}" {flood}/></filter></defs>"#,
            d = blur / 2.,
            flood = paint("flood-color", "flood-opacity", color),
        ));
    }
    svg.push_str(&format!(r#"<g opacity="{OPACITY}">"#));
    for k in (1..=behind).rev() {
        let shift = k as f32 * drag_flight::STACK_STEP;
        svg.push_str(&format!(
            r#"<rect x="{x}" y="{y}" width="{cw}" height="{ch}" rx="{r}" {fill} {stroke} stroke-width="1"/>"#,
            x = left + 0.5 + shift,
            y = top + 0.5 + shift,
            cw = card_w - 1.,
            ch = card_h - 1.,
            r = look.radius,
            fill = paint("fill", "fill-opacity", look.card),
            stroke = paint("stroke", "stroke-opacity", look.edge),
        ));
    }
    svg.push_str(&format!(
        r#"<rect x="{x}" y="{y}" width="{cw}" height="{ch}" rx="{r}" {fill} {stroke} stroke-width="1"{filter}/>"#,
        x = left + 0.5,
        y = top + 0.5,
        cw = card_w - 1.,
        ch = card_h - 1.,
        r = look.radius,
        fill = paint("fill", "fill-opacity", look.card),
        stroke = paint("stroke", "stroke-opacity", look.edge),
        filter = if shadow_color.is_some() { r#" filter="url(#s)""# } else { "" },
    ));
    let middle = top + card_h / 2.;
    // The baseline that centres the font's x-height-ish body on the line, as GPUI does.
    let baseline = middle + size * 0.35;
    let name_x = left + border + pad_x + icon + gap;
    push_text(&mut svg, &name, name_x, baseline, size, look.ink);
    if let Some(badge) = &badge {
        let bx = name_x + name_w + gap;
        svg.push_str(&format!(
            r#"<rect x="{bx}" y="{by}" width="{badge_w}" height="{line}" rx="{r}" {fill}/>"#,
            by = middle - line / 2.,
            r = line / 2.,
            fill = paint("fill", "fill-opacity", look.badge),
        ));
        push_text(
            &mut svg,
            badge,
            bx + f32::from(space::S4),
            baseline,
            size,
            look.on_badge,
        );
    }
    svg.push_str("</g></svg>");

    let tree = usvg::Tree::from_str(&svg, &options()).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(
        (width * look.scale).ceil() as u32,
        (height * look.scale).ceil() as u32,
    )?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(look.scale, look.scale),
        &mut pixmap.as_mut(),
    );
    if let Some(glyph) = look
        .glyph
        .as_deref()
        .and_then(|bytes| tinted_glyph(bytes, icon, look))
    {
        let x = ((left + border + pad_x) * look.scale).round() as i32;
        let y = ((middle - icon / 2.) * look.scale).round() as i32;
        pixmap.draw_pixmap(
            x,
            y,
            glyph.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            tiny_skia::Transform::identity(),
            None,
        );
    }

    let (w, h) = (pixmap.width(), pixmap.height());
    let mut bgra = pixmap.take();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Picture {
        width: w,
        height: h,
        bgra,
        pointer: (
            ((left - POINTER_GAP) * look.scale).round() as i32,
            (middle * look.scale).round() as i32,
        ),
    })
}

/// The glyph as GPUI draws it: its shape as a mask, filled with the kind's tint.
fn tinted_glyph(bytes: &[u8], icon: f32, look: &Look) -> Option<tiny_skia::Pixmap> {
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let edge = (icon * look.scale).round().max(1.) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(edge, edge)?;
    let size = tree.size();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(edge as f32 / size.width(), edge as f32 / size.height()),
        &mut pixmap.as_mut(),
    );
    let alpha = |a: u8| f32::from(a) / 255. * look.tint.a * OPACITY;
    for pixel in pixmap.data_mut().as_chunks_mut::<4>().0 {
        let a = alpha(pixel[3]);
        let channel = |c: f32| (c * a * 255.).round().clamp(0., 255.) as u8;
        pixel[0] = channel(look.tint.r);
        pixel[1] = channel(look.tint.g);
        pixel[2] = channel(look.tint.b);
        pixel[3] = (a * 255.).round().clamp(0., 255.) as u8;
    }
    Some(pixmap)
}

/// The bundled interface face, set up once: theme fonts are not used in the drag image.
fn options() -> usvg::Options<'static> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let fontdb = FONTS.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_font_data(fonts::ui_regular().to_vec());
        Arc::new(db)
    });
    usvg::Options {
        fontdb: fontdb.clone(),
        font_family: fonts::UI_FONT.to_owned(),
        ..usvg::Options::default()
    }
}

fn push_text(svg: &mut String, value: &str, x: f32, y: f32, size: f32, color: Rgba) {
    svg.push_str(&format!(
        r#"<text x="{x}" y="{y}" font-family="{family}" font-size="{size}" xml:space="preserve" {fill}>"#,
        family = fonts::UI_FONT,
        fill = paint("fill", "fill-opacity", color),
    ));
    escape_into(svg, value);
    svg.push_str("</text>");
}

/// `name="#rrggbb" opacity="a"` for an SVG paint attribute.
fn paint(name: &str, opacity: &str, color: Rgba) -> String {
    let byte = |c: f32| (c.clamp(0., 1.) * 255.).round() as u8;
    format!(
        r##"{name}="#{:02x}{:02x}{:02x}" {opacity}="{}""##,
        byte(color.r),
        byte(color.g),
        byte(color.b),
        color.a.clamp(0., 1.)
    )
}

/// XML text: the five special characters escaped, and the characters XML 1.0 forbids dropped.
fn escape_into(out: &mut String, value: &str) {
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(' '),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
}

/// The inked width of `value` in the interface face at `size`; 0 when it has no outline.
fn measure(value: &str, size: f32) -> f32 {
    let mut svg = String::with_capacity(value.len() + 200);
    svg.push_str(r#"<svg xmlns="http://www.w3.org/2000/svg" width="4000" height="100">"#);
    push_text(&mut svg, value, 0., 50., size, Rgba::default());
    svg.push_str("</svg>");
    usvg::Tree::from_str(&svg, &options())
        .map(|tree| tree.root().abs_bounding_box().width())
        .unwrap_or(0.)
}

/// `name` whole when it fits in `room`, else its longest start that fits with an ellipsis.
fn fit(name: &str, size: f32, room: f32) -> String {
    if measure(name, size) <= room {
        return name.to_owned();
    }
    let chars: Vec<char> = name.chars().collect();
    let with = |n: usize| -> String {
        let mut s: String = chars[..n].iter().collect();
        s.push('…');
        s
    };
    // Binary search on the number of characters kept: at most 9 measurements for 256.
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if measure(&with(mid), size) <= room {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    with(lo)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(name: &str, count: usize) -> Look {
        let svg: Arc<[u8]> = Arc::from(
            &br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16"/></svg>"#[..],
        );
        let gray = Rgba {
            r: 0.2,
            g: 0.2,
            b: 0.2,
            a: 1.,
        };
        Look {
            name: name.to_owned(),
            count,
            glyph: Some(svg),
            card: gray,
            edge: gray,
            ink: Rgba {
                r: 1.,
                g: 1.,
                b: 1.,
                a: 1.,
            },
            tint: Rgba {
                r: 1.,
                g: 0.,
                b: 0.,
                a: 1.,
            },
            badge: gray,
            on_badge: gray,
            shadow: None,
            radius: 6.,
            scale: 1.5,
        }
    }

    #[test]
    fn the_drag_image_is_the_ghost_not_a_blank_box() {
        let picture = picture(&look("holiday.jpg", 3)).expect("painted");
        assert_eq!(
            picture.bgra.len(),
            (picture.width * picture.height * 4) as usize
        );
        // Pointer inside the image, left of the card.
        assert!(picture.pointer.0 >= 0 && (picture.pointer.0 as u32) < picture.width);
        assert!(picture.pointer.1 >= 0 && (picture.pointer.1 as u32) < picture.height);
        // The name was drawn: white ink pixels exist; the glyph: red ones (BGRA order).
        let pixels: Vec<&[u8; 4]> = picture.bgra.as_chunks::<4>().0.iter().collect();
        assert!(
            pixels
                .iter()
                .any(|p| p[0] > 200 && p[1] > 200 && p[2] > 200)
        );
        assert!(pixels.iter().any(|p| p[2] > 200 && p[1] < 30 && p[0] < 30));
    }

    #[test]
    fn several_items_show_a_stack_and_a_crowd_stops_at_five_cards() {
        let one = picture(&look("a", 1)).expect("painted");
        let three = picture(&look("a", 3)).expect("painted");
        let crowd = picture(&look("a", 400)).expect("painted");
        // Cards behind the front one add height (the badge only adds width).
        assert!(three.height > one.height);
        assert!(crowd.height > three.height);
        let five = picture(&look("a", 5)).expect("painted");
        assert_eq!(crowd.height, five.height, "at most five cards are drawn");
    }

    #[test]
    fn a_hostile_name_is_escaped_and_cut_to_the_width() {
        let long = format!("<&\"'>\u{1}{}", "w".repeat(400));
        let wide = picture(&look(&long, 1)).expect("painted");
        assert!(wide.width as f32 <= (MAX_WIDTH + 2. * POINTER_GAP) * 1.5 + 2.);
        let cut = fit(&long, 13., 100.);
        assert!(cut.ends_with('…') && cut.chars().count() < 60);
        assert!(picture(&look("", 1)).is_some());
    }
}
