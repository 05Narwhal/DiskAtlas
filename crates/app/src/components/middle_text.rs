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

//! One line of text fitted to the width it is given: a file name cut in the middle (X6 Z5) or
//! at the end, with the whole text in a tooltip (GPUI's `truncate` only cuts the end), or a
//! fact (a size, a format) shown whole or not at all (Y4 U1).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    App, AvailableSpace, Bounds, Div, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, ShapedLine, SharedString, Stateful, Style, Window, div,
    prelude::*, px, size,
};

use crate::components::sidebar::tooltip;
use crate::format;
use crate::theme::motion::{self, Timing};

/// `name` on one line, in the parent's text style. `id` must be unique in the window.
pub fn file_name(id: &'static str, name: SharedString) -> Stateful<Div> {
    let full = name.clone();
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .child(MiddleText {
            name,
            cut: Cut::Middle,
        })
        .tooltip(move |_, cx| tooltip(full.clone(), cx))
}

/// `text` on one line with the end cut to an ellipsis to the width it is given. GPUI's own
/// `truncate` shapes the line once, at its natural width, and keeps that size when a flex row
/// later gives the element less, so it clips with no ellipsis (Y2 B1); this one shapes again
/// on every layout.
pub fn end_line(text: SharedString) -> Div {
    cut_line(text, Cut::End)
}

/// [`end_line`] for a title in a flex parent that sizes itself from a minimum-content probe (the
/// storage bar's header): the line is whole for that probe and is cut to the width it is given.
pub fn end_title(text: SharedString) -> Div {
    cut_line(text, Cut::EndWhole)
}

/// [`end_line`] for a note beside a name: where nothing of it would be left but the ellipsis,
/// nothing is painted (Y4 U1).
pub fn note_line(text: SharedString) -> Div {
    cut_line(text, Cut::EndOrNothing)
}

fn cut_line(text: SharedString, cut: Cut) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .child(MiddleText { name: text, cut })
}

/// [`end_line`] with the whole text in a tooltip. `id` must be unique in the window.
pub fn end_label(id: impl Into<ElementId>, text: SharedString) -> Stateful<Div> {
    let full = text.clone();
    end_line(text)
        .id(id)
        .tooltip(move |_, cx| tooltip(full.clone(), cx))
}

/// `text` on one line, whole or not at all: while the width it is given holds it, it is
/// painted; when it does not, it fades out, and it fades back in when the width returns (Y4
/// U1: a sidebar size never reads as an ellipsis). It gives way in a flex row, so whatever
/// should be cut before it needs a smaller claim on the row (a basis of nothing and a small
/// minimum width). `id` must be unique among its siblings.
pub fn whole_line(id: impl Into<ElementId>, text: SharedString) -> WholeLine {
    WholeLine {
        id: id.into(),
        text,
    }
}

/// The element of [`whole_line`].
pub struct WholeLine {
    id: ElementId,
    text: SharedString,
}

/// Whether a [`whole_line`] shows, and the fade under way between the two.
#[derive(Debug, Clone, Copy)]
struct Fade {
    shown: bool,
    /// When the last change started, and the opacity it started from.
    changed: Option<(Instant, f32)>,
}

impl Fade {
    /// A line drawn for the first time shows or hides at once.
    fn new(fits: bool) -> Self {
        Self {
            shown: fits,
            changed: None,
        }
    }

    /// The opacity at `now` for a line that `fits` or not, and whether it is still changing.
    fn step(&mut self, fits: bool, now: Instant, timing: Timing) -> (f32, bool) {
        if fits != self.shown {
            let (from, _) = self.at(now, timing);
            self.shown = fits;
            self.changed = Some((now, from));
        }
        let (opacity, moving) = self.at(now, timing);
        if !moving {
            self.changed = None;
        }
        (opacity, moving)
    }

    fn at(&self, now: Instant, timing: Timing) -> (f32, bool) {
        let target = if self.shown { 1.0 } else { 0.0 };
        let Some((start, from)) = self.changed else {
            return (target, false);
        };
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= timing.duration {
            return (target, false);
        }
        let t = elapsed.as_secs_f32() / timing.duration.as_secs_f32();
        (from + (target - from) * timing.easing.apply(t), true)
    }
}

impl IntoElement for WholeLine {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for WholeLine {
    /// The line at its natural width, and its height.
    type RequestLayoutState = (ShapedLine, Pixels);
    /// True when the bounds hold the whole line.
    type PrepaintState = bool;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style
            .line_height
            .to_pixels(font_size.into(), window.rem_size());
        let text = SharedString::from(self.text.replace(['\n', '\r'], " "));
        let run = style.to_run(text.len());
        let line = window
            .text_system()
            .shape_line(text, font_size, &[run], None);
        let natural = size(line.width.ceil(), line_height);
        let mut layout = Style::default();
        // Without this its least width is its whole width, and it could never be told to go.
        layout.min_size.width = px(0.).into();
        let id = window.request_measured_layout(layout, move |known, _, _, _| {
            size(known.width.unwrap_or(natural.width), natural.height)
        });
        (id, (line, line_height))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (line, _): &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) -> bool {
        // Half a pixel of slack for layout rounding.
        bounds.size.width + px(0.5) >= line.width
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (line, line_height): &mut Self::RequestLayoutState,
        fits: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else {
            return;
        };
        let timing = motion::timing_for(motion::QUICK, motion::reduced(cx));
        let fits = *fits;
        let (opacity, moving) = window.with_element_state(id, |fade: Option<Fade>, _| {
            let mut fade = fade.unwrap_or_else(|| Fade::new(fits));
            (fade.step(fits, Instant::now(), timing), fade)
        });
        if moving {
            window.request_animation_frame();
        }
        if opacity <= 0. {
            return;
        }
        // A fading line is shaped again in a fainter colour: GPUI's element opacity is private.
        let faded = (opacity < 1.).then(|| {
            let style = window.text_style();
            let mut run = style.to_run(line.text.len());
            run.color.a *= opacity;
            let font_size = style.font_size.to_pixels(window.rem_size());
            window
                .text_system()
                .shape_line(line.text.clone(), font_size, &[run], None)
        });
        // A paint failure drops this one line for a frame; there is nothing to recover.
        let _ = faded
            .as_ref()
            .unwrap_or(line)
            .paint(bounds.origin, *line_height, window, cx);
    }
}

/// The longest start of `text`, with an ellipsis, that `width` of `measure` still holds.
fn elide_end(text: &str, width: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(text) <= width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let with_ellipsis = |n: usize| {
        let mut cut: String = chars[..n].iter().collect();
        cut.push('\u{2026}');
        cut
    };
    let (mut low, mut high) = (0, chars.len());
    while low < high {
        let mid = (low + high).div_ceil(2);
        if measure(&with_ellipsis(mid)) <= width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    with_ellipsis(low)
}

/// [`elide_end`], but nothing at all where only the ellipsis would be left of `text`.
fn elide_note(text: &str, width: f32, measure: impl Fn(&str) -> f32) -> String {
    let cut = elide_end(text, width, measure);
    if cut == "\u{2026}" && text != cut {
        String::new()
    } else {
        cut
    }
}

struct MiddleText {
    name: SharedString,
    cut: Cut,
}

/// Where a line that is too long loses its characters.
#[derive(Clone, Copy)]
enum Cut {
    Middle,
    End,
    /// [`Cut::End`] that is whole for a minimum-content probe.
    EndWhole,
    /// The end, and the whole line when only the ellipsis would be left.
    EndOrNothing,
}

impl IntoElement for MiddleText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for MiddleText {
    /// The line shaped by the last measurement, its height and the width it was cut to.
    type RequestLayoutState = Rc<RefCell<Option<(ShapedLine, Pixels, Option<f32>)>>>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style
            .line_height
            .to_pixels(font_size.into(), window.rem_size());
        // A line break in a name would not shape as one line.
        let name = self.name.replace(['\n', '\r'], " ");
        let cut = self.cut;
        let shaped = Self::RequestLayoutState::default();
        let measured = shaped.clone();
        let layout =
            window.request_measured_layout(Style::default(), move |known, space, window, _| {
                let available = known.width.or(match space.width {
                    AvailableSpace::Definite(width) => Some(width),
                    // A line that reports its whole width to a minimum-content probe: a flex
                    // parent that resolves its size from that probe (the storage bar's title)
                    // kept the ellipsis alone otherwise (Y5 U3). The width it is finally given
                    // still cuts it. Opt-in: on a sidebar heading it made a long name overflow.
                    AvailableSpace::MinContent if matches!(cut, Cut::EndWhole) => None,
                    AvailableSpace::MinContent => Some(px(0.)),
                    AvailableSpace::MaxContent => None,
                });
                let shape = |text: &str| {
                    window.text_system().shape_line(
                        SharedString::from(text.to_owned()),
                        font_size,
                        &[style.to_run(text.len())],
                        None,
                    )
                };
                let measure = |text: &str| f32::from(shape(text).width);
                let cut_to = available.map(|width| f32::from(width.ceil()));
                let text = match available {
                    None => name.as_str().into(),
                    Some(width) => {
                        let width = f32::from(width.ceil());
                        match cut {
                            Cut::Middle => format::elide_name_middle(&name, width, measure),
                            Cut::End | Cut::EndWhole => elide_end(&name, width, measure).into(),
                            Cut::EndOrNothing => elide_note(&name, width, measure).into(),
                        }
                    }
                };
                let line = shape(&text);
                let bounds = size(line.width.ceil(), line_height);
                measured.replace(Some((line, line_height, cut_to)));
                bounds
            });
        (layout, shaped)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaped: &mut Self::RequestLayoutState,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some((line, line_height, cut_to)) = shaped.borrow().clone() else {
            return;
        };
        // Flex may probe a line at other widths (its minimum, its maximum) after the one it
        // settles on, and the last probe is what was shaped: cut it again to the width it was
        // really given (Y5 U1: a sidebar name stuck at "J…" with room to spare).
        // A line a flex row laid out wider than the box that holds it (a frame that shrank after
        // the line was measured: a disk heading with a long name) is cut to what that box shows,
        // so its ellipsis is seen (Y5 U4).
        let visible = {
            let mask = window.content_mask().bounds;
            let room = mask.right() - bounds.origin.x;
            if matches!(self.cut, Cut::End) && room > px(0.) && room + px(0.5) < bounds.size.width {
                Some(room)
            } else {
                None
            }
        };
        let bounds = match visible {
            Some(room) => Bounds {
                origin: bounds.origin,
                size: size(room, bounds.size.height),
            },
            None => bounds,
        };
        let recut = visible.is_some()
            || cut_to
                .is_some_and(|width| (width - f32::from(bounds.size.width.ceil())).abs() > 0.5);
        let line = match cut_to {
            _ if recut => {
                let style = window.text_style();
                let font_size = style.font_size.to_pixels(window.rem_size());
                let text = self.name.replace(['\n', '\r'], " ");
                let shape = |text: &str| {
                    window.text_system().shape_line(
                        SharedString::from(text.to_owned()),
                        font_size,
                        &[style.to_run(text.len())],
                        None,
                    )
                };
                let measure = |text: &str| f32::from(shape(text).width);
                let width = f32::from(bounds.size.width.ceil());
                let text: String = match self.cut {
                    Cut::Middle => format::elide_name_middle(&text, width, measure).into(),
                    Cut::End | Cut::EndWhole => elide_end(&text, width, measure),
                    Cut::EndOrNothing => elide_note(&text, width, measure),
                };
                shape(&text)
            }
            _ => line,
        };
        // A paint failure drops this one line for a frame; there is nothing to recover.
        let _ = line.paint(bounds.origin, line_height, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::{Fade, elide_end, elide_note};
    use crate::theme::motion;

    /// One pixel per character.
    fn measure(text: &str) -> f32 {
        text.chars().count() as f32
    }

    #[test]
    fn end_elision_fits_or_leaves_text_alone() {
        assert_eq!(elide_end("Local Disk", 20., measure), "Local Disk");
        assert_eq!(elide_end("Lexar SSD NM790", 8., measure), "Lexar S\u{2026}");
        assert_eq!(elide_end("Lexar", 0., measure), "\u{2026}");
        assert_eq!(elide_end("", 0., measure), "");
        assert_eq!(elide_note("Lexar SSD", 3., measure), "Le\u{2026}");
        assert_eq!(elide_note("Lexar SSD", 1., measure), "");
        assert_eq!(elide_note("\u{2026}", 1., measure), "\u{2026}");
    }

    #[test]
    fn a_fact_fades_when_it_stops_fitting_and_comes_back() {
        let timing = motion::QUICK;
        let start = Instant::now();
        // First drawn: at once, either way.
        assert_eq!(Fade::new(true).step(true, start, timing), (1.0, false));
        assert_eq!(Fade::new(false).step(false, start, timing), (0.0, false));
        // Stops fitting: starts whole and ends gone.
        let mut fade = Fade::new(true);
        assert_eq!(fade.step(false, start, timing), (1.0, true));
        let half = start + timing.duration / 2;
        let (middle, moving) = fade.step(false, half, timing);
        assert!(moving && middle > 0.0 && middle < 1.0);
        // The width returns mid-fade: it turns back from where it was.
        let (turned, _) = fade.step(true, half, timing);
        assert!((turned - middle).abs() < 1e-3);
        assert_eq!(
            fade.step(true, half + timing.duration, timing),
            (1.0, false)
        );
        // A length of nothing never moves.
        let mut instant = Fade::new(true);
        assert_eq!(instant.step(false, start, motion::INSTANT), (0.0, false));
    }
}
