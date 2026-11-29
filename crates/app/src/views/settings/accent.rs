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

//! Appearance's accent colour block (Y1 U2): eight suggested swatches, then a custom picker (a
//! saturation/value square, a hue strip and a hex field) with a live preview. Every change goes
//! to [`Settings`] at once; the theme repaints from it and fits the colour to the surfaces
//! (`Colors::set_accent_rgb`), so a pick that is too light or too dark is nudged, not refused.
//!
//! The hex field takes its keys through the same interceptor as the label names; F's shared text
//! field replaces it when it lands.

use gpui::{
    AnyElement, Bounds, Context, DispatchPhase, Div, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Window, canvas, div, hsla, linear_color_stop,
    linear_gradient, prelude::*, px, rgb, transparent_black,
};

use super::SettingsView;
use crate::state::settings::{SettingValue, Settings};
use crate::theme::colors::{ACCENT_IDS, accent_base, contrast, hsv_to_rgb, parse_hex, rgb_to_hsv};
use crate::theme::scale::{radius, size as sizes, space, text};
use crate::theme::{Appearance, Colors, Theme};

/// The saturation/value square's size and the hue strip's height.
const SQUARE_W: f32 = 232.;
const SQUARE_H: f32 = 140.;
const STRIP_H: f32 = 14.;
/// A swatch's size.
const SWATCH: f32 = 28.;

/// What the pointer is dragging.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum AccentDrag {
    Square,
    Hue,
}

/// The sixteen-bit-free hex text of `value`, upper case, no `#`.
fn hex_text(value: u32) -> String {
    format!("{value:06X}")
}

/// The point of `at` inside `bounds` as fractions, each clamped to 0 to 1.
fn fraction(bounds: Bounds<Pixels>, at: Point<Pixels>) -> (f32, f32) {
    let x = (at.x - bounds.origin.x) / bounds.size.width.max(px(1.));
    let y = (at.y - bounds.origin.y) / bounds.size.height.max(px(1.));
    (x.clamp(0., 1.), y.clamp(0., 1.))
}

impl SettingsView {
    /// The colour the picker shows: the custom colour while "custom" is chosen, else the chosen
    /// swatch's base. Kept as hue, saturation and value so a grey keeps its hue while dragging.
    fn accent_hsv(&mut self, cx: &Context<Self>) -> (f32, f32, f32) {
        if let Some(hsv) = self.accent_hsv {
            return hsv;
        }
        let settings = Settings::get(cx);
        let value = if settings.choice_of("accent") == "custom" {
            settings.text_of("accent_custom").and_then(parse_hex)
        } else {
            accent_base(settings.choice_of("accent"))
        }
        .unwrap_or(0x2456B8);
        let hsv = rgb_to_hsv(value);
        self.accent_hsv = Some(hsv);
        hsv
    }

    /// Makes `value` the custom accent, now.
    fn apply_custom_accent(&mut self, value: u32, cx: &mut Context<Self>) {
        Settings::set(cx, "accent_custom", SettingValue::Text(hex_text(value)));
        if Settings::get(cx).choice_of("accent") != "custom" {
            Settings::set(cx, "accent", SettingValue::Choice("custom"));
        }
        cx.notify();
    }

    /// Chooses a suggested swatch; the picker follows it.
    fn pick_accent(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.stop_recording();
        self.accent_hsv = accent_base(id).map(rgb_to_hsv);
        Settings::set(cx, "accent", SettingValue::Choice(id));
        self.moves += 1;
        cx.notify();
    }

    /// The pointer at `at` while the square or the strip is held.
    fn accent_pointer(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.accent_drag else {
            return;
        };
        let (h, s, v) = self.accent_hsv(cx);
        let next = match drag {
            AccentDrag::Square => {
                let (x, y) = fraction(self.accent_square.get(), at);
                (h, x, 1. - y)
            }
            AccentDrag::Hue => {
                let (x, _) = fraction(self.accent_strip.get(), at);
                (x * 360., s, v)
            }
        };
        self.accent_hsv = Some(next);
        self.apply_custom_accent(hsv_to_rgb(next.0, next.1, next.2), cx);
    }

    /// Starts typing in the hex field; every key goes to it until Enter or Escape.
    fn start_hex_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_recording();
        let (h, s, v) = self.accent_hsv(cx);
        let mut edit = crate::state::rename::RenameEdit::new("");
        edit.insert(&hex_text(hsv_to_rgb(h, s, v)));
        edit.select_all();
        self.hex_edit = Some(edit);
        let view = cx.entity().downgrade();
        let handle = window.window_handle();
        self.recorder = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            cx.stop_propagation();
            let keystroke = event.keystroke.clone();
            view.update(cx, |this, cx| this.hex_key(keystroke, cx)).ok();
        }));
        cx.notify();
    }

    /// One key while the hex is being typed. A complete colour applies as it is typed.
    fn hex_key(&mut self, keystroke: gpui::Keystroke, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.hex_edit else {
            return;
        };
        let plain = !keystroke.modifiers.control && !keystroke.modifiers.platform;
        let extend = keystroke.modifiers.shift;
        let mut typed: Option<String> = None;
        match keystroke.key.as_str() {
            "escape" | "enter" => {
                self.stop_recording();
                cx.notify();
                return;
            }
            "backspace" => edit.backspace(),
            "delete" => edit.delete(),
            "left" => edit.left(extend),
            "right" => edit.right(extend),
            "home" => edit.home(extend),
            "end" => edit.end(extend),
            "a" if !plain => edit.select_all(),
            "v" if !plain => typed = cx.read_from_clipboard().and_then(|item| item.text()),
            _ if plain => typed = keystroke.key_char.clone(),
            _ => {}
        }
        if let Some(typed) = typed {
            let digits: String = typed.chars().filter(char::is_ascii_hexdigit).collect();
            let selected = edit.selection();
            let room = 6 - edit.text().len().min(6) + (selected.end - selected.start);
            let digits: String = digits.chars().take(room).collect();
            edit.insert(&digits.to_uppercase());
        }
        if let Some(value) = parse_hex(edit.text()) {
            self.accent_hsv = Some(rgb_to_hsv(value));
            self.apply_custom_accent(value, cx);
        }
        cx.notify();
    }

    /// One suggested swatch: the colour as it will look in the theme now, ringed when chosen.
    fn render_swatch(
        &mut self,
        index: usize,
        id: &'static str,
        night: bool,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut probe = colors;
        probe.set_accent(id, None, night);
        let chosen = Settings::get(cx).choice_of("accent") == id;
        let focus = self.control_focus(id, cx);
        let swatch = div()
            .id(("settings-accent-swatch", index))
            .track_focus(&focus)
            .flex_none()
            .size(px(SWATCH + 8.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_2()
            .border_color(if chosen {
                colors.ink
            } else {
                transparent_black()
            })
            .cursor_pointer()
            .hover(move |style| style.border_color(colors.ink3))
            .focus(move |style| {
                crate::theme::keyboard_only(style, |style| style.border_color(colors.ink))
            })
            .child(
                div()
                    .size(px(SWATCH))
                    .rounded_full()
                    .bg(probe.mark)
                    .border_1()
                    .border_color(colors.line),
            );
        Self::pressable(swatch, cx, move |this, _, cx| this.pick_accent(id, cx)).into_any_element()
    }

    /// The accent block of Appearance.
    pub(super) fn render_accent(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        let night = Theme::get(cx).appearance == Appearance::Night;
        let (h, s, v) = self.accent_hsv(cx);
        let value = hsv_to_rgb(h, s, v);
        let custom = Settings::get(cx).choice_of("accent") == "custom";
        let dragging = self.accent_drag;
        let view = cx.entity();

        let swatches = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(space::S4)
            .children(
                ACCENT_IDS
                    .iter()
                    .enumerate()
                    .map(|(i, id)| self.render_swatch(i, id, night, colors, cx)),
            );

        // The square: the hue at full saturation, white fading in from the left, black from below.
        let hue_colour = rgb(hsv_to_rgb(h, 1., 1.));
        let white = hsla(0., 0., 1., 1.);
        let white_clear = hsla(0., 0., 1., 0.);
        let black = hsla(0., 0., 0., 1.);
        let black_clear = hsla(0., 0., 0., 0.);
        let overlay = |gradient| div().absolute().top_0().left_0().size_full().bg(gradient);
        let ring = |x: f32, y: f32| {
            div()
                .absolute()
                .left(relative_px(x, SQUARE_W) - px(7.))
                .top(relative_px(y, SQUARE_H) - px(7.))
                .size(px(14.))
                .rounded_full()
                .border_2()
                .border_color(white)
                .shadow_sm()
        };
        let square_view = view.clone();
        let square_cell = self.accent_square.clone();
        let square = div()
            .id("settings-accent-square")
            .relative()
            .flex_none()
            .w(px(SQUARE_W))
            .h(px(SQUARE_H))
            .overflow_hidden()
            .rounded(radius::row())
            .border_1()
            .border_color(colors.line)
            .cursor_crosshair()
            .bg(hue_colour)
            .child(overlay(linear_gradient(
                90.,
                linear_color_stop(white, 0.),
                linear_color_stop(white_clear, 1.),
            )))
            .child(overlay(linear_gradient(
                180.,
                linear_color_stop(black_clear, 0.),
                linear_color_stop(black, 1.),
            )))
            .child(ring(s, 1. - v))
            .child(
                canvas(
                    move |bounds, _, _| square_cell.set(bounds),
                    move |_, (), window, _| {
                        drag_listeners(dragging.is_some(), &square_view, window);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.stop_recording();
                    this.accent_drag = Some(AccentDrag::Square);
                    this.accent_pointer(event.position, cx);
                }),
            );

        // The hue strip: six gradients between the primaries and the secondaries.
        let strip_cell = self.accent_strip.clone();
        let segments = (0..6).map(|i| {
            let from = rgb(hsv_to_rgb(i as f32 * 60., 1., 1.));
            let to = rgb(hsv_to_rgb((i + 1) as f32 * 60., 1., 1.));
            div().flex_1().h_full().bg(linear_gradient(
                90.,
                linear_color_stop(from, 0.),
                linear_color_stop(to, 1.),
            ))
        });
        let strip = div()
            .id("settings-accent-hue")
            .relative()
            .flex_none()
            .flex()
            .flex_row()
            .w(px(SQUARE_W))
            .h(px(STRIP_H))
            .overflow_hidden()
            .rounded_full()
            .border_1()
            .border_color(colors.line)
            .cursor_pointer()
            .children(segments)
            .child(
                div()
                    .absolute()
                    .left(relative_px(h / 360., SQUARE_W) - px(3.))
                    .top_0()
                    .w(px(6.))
                    .h_full()
                    .rounded_full()
                    .border_2()
                    .border_color(white)
                    .shadow_sm(),
            )
            .child(
                canvas(move |bounds, _, _| strip_cell.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.stop_recording();
                    this.accent_drag = Some(AccentDrag::Hue);
                    this.accent_pointer(event.position, cx);
                }),
            );

        // The hex field.
        let editing = self.hex_edit.as_ref().map(|edit| {
            let at = edit.selection().end.min(edit.text().len());
            let (before, after) = edit.text().split_at(at);
            format!("{before}\u{2502}{after}")
        });
        let shown = editing.clone().unwrap_or_else(|| hex_text(value));
        let hex = div()
            .id("settings-accent-hex")
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w(px(112.))
            .h(sizes::CONTROL)
            .px(space::S8)
            .gap(space::S2)
            .rounded(radius::field())
            .bg(colors.field)
            .border_1()
            .border_color(if editing.is_some() {
                colors.ink
            } else {
                colors.line
            })
            .cursor_text()
            .text_size(text::BODY.size)
            .text_color(colors.ink)
            .child(div().text_color(colors.ink3).child("#"))
            .child(shown)
            .on_click(cx.listener(|this, _, window, cx| this.start_hex_edit(window, cx)));

        // The preview: a selected row and a link in the colours the theme now holds.
        let picked: gpui::Hsla = rgb(value).into();
        let mut probe = colors;
        probe.set_accent_rgb(value, night);
        let nudged = custom && contrast(picked, colors.sheet) < 3. || {
            let (a, b) = (picked.l, probe.mark.l);
            custom && (a - b).abs() > 0.04
        };
        // One fixed box: the note is always laid out (hidden when not needed), so the pill's
        // width and the column's height do not change with the colour (y2 U2).
        let preview = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(160.))
            .gap(space::S8)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(sizes::CONTROL)
                    .px(space::S12)
                    .rounded(radius::row())
                    .bg(colors.mark)
                    .text_size(text::BODY.size)
                    .text_color(colors.on_mark)
                    .child("Selected item"),
            )
            .child(
                div()
                    .text_size(text::BODY.size)
                    .text_color(colors.pin)
                    .child("A pinned folder"),
            )
            .child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .opacity(if nudged { 1. } else { 0. })
                    .child(if night {
                        "Adjusted to stay readable on the dark theme"
                    } else {
                        "Adjusted to stay readable on the light theme"
                    }),
            );

        div()
            .flex()
            .flex_col()
            .mb(space::S24)
            .child(Self::group_head("Accent colour", false, colors))
            .child(
                div()
                    .mb(space::S8)
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .child(
                        "The selection and pins in the built-in themes. A colour that would be \
                         hard to read is nudged, never refused",
                    ),
            )
            .child(swatches)
            .child(
                div()
                    .mt(space::S12)
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(space::S24)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(space::S8)
                            .child(square)
                            .child(strip)
                            .child(hex),
                    )
                    .child(preview),
            )
    }
}

/// `fraction` of `extent` as pixels.
fn relative_px(fraction: f32, extent: f32) -> Pixels {
    px(fraction.clamp(0., 1.) * extent)
}

/// While a drag runs, the window's pointer moves and the release go to the picker, so the drag
/// goes on when the pointer leaves the square or the strip.
fn drag_listeners(active: bool, view: &gpui::Entity<SettingsView>, window: &mut Window) {
    if !active {
        return;
    }
    let moving = view.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            let at = event.position;
            moving.update(cx, |this, cx| this.accent_pointer(at, cx));
        }
    });
    let released = view.clone();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            released.update(cx, |this, cx| {
                this.accent_drag = None;
                cx.notify();
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    #[test]
    fn fraction_is_clamped_to_the_bounds() {
        let bounds = Bounds::new(point(px(10.), px(20.)), gpui::size(px(100.), px(50.)));
        assert_eq!(fraction(bounds, point(px(60.), px(45.))), (0.5, 0.5));
        assert_eq!(fraction(bounds, point(px(-40.), px(500.))), (0., 1.));
    }

    #[test]
    fn hex_text_is_six_upper_case_digits() {
        assert_eq!(hex_text(0x00ab0c), "00AB0C");
    }
}
