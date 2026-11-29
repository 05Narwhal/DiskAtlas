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

//! The path as clickable segments, as Explorer draws it: every folder above the current one is a
//! link, the current folder is bold text. When the path is wider than the space, as many trailing
//! segments as fit are shown and the earlier ones fold into a "…" button whose menu lists them.
//! What is left of the bar after the last segment (at least `EDIT_ZONE`) drags the window; a click
//! there does nothing (X9 item 8). The path field opens from the keyboard and the context menu.
//! Every segment has a hover fill, a pointer and a darker pressed fill.

use std::rc::Rc;

use gpui::{
    Animation, AnimationExt, AnyElement, App, FontWeight, IntoElement, MouseButton, MouseDownEvent,
    Pixels, Point, RenderOnce, SharedString, Window, canvas, deferred, div, prelude::*, px, svg,
};

use crate::assets::icon;
use crate::state::dnd::accept_drops;
use crate::theme::{
    Glyph, Theme, metrics, motion,
    scale::{elevation, radius, space, text},
};

/// The least width left after the last segment for the click that edits the path.
const EDIT_ZONE: Pixels = px(48.);
/// The width of the "…" button.
const FOLD_BUTTON: Pixels = px(28.);

/// What a click on a segment does: gets the segment's depth.
type SelectHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// What a right press on a segment does: gets the segment's depth and the pointer's place.
type ContextHandler = Rc<dyn Fn(usize, Point<Pixels>, &mut Window, &mut App)>;

/// What a click on the bar's own space (not on a segment) does.
type EditHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// The breadcrumb: one segment per folder of the path, root first.
#[derive(IntoElement)]
pub struct Breadcrumb {
    names: Vec<SharedString>,
    on_select: SelectHandler,
    on_context_menu: Option<ContextHandler>,
    on_edit: Option<EditHandler>,
    window_drag: bool,
    drop_targets: Vec<Option<std::path::PathBuf>>,
    /// The segment that is an archive: it shows the archive glyph before its name.
    archive_at: Option<usize>,
}

impl Breadcrumb {
    /// A breadcrumb over `names`, root first. `on_select` gets the depth (0 is the root) of the
    /// segment the user clicked. The last segment is the current folder and is not clickable.
    pub fn new(
        names: Vec<SharedString>,
        on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            names,
            on_select: Rc::new(on_select),
            on_context_menu: None,
            on_edit: None,
            window_drag: false,
            drop_targets: Vec::new(),
            archive_at: None,
        }
    }

    /// Marks the segment at `depth` as an archive, drawn with the archive glyph.
    pub fn archive_at(mut self, depth: Option<usize>) -> Self {
        self.archive_at = depth;
        self
    }

    /// The host folder each segment stands for (by depth); a segment with one takes drops.
    pub fn drop_targets(mut self, targets: Vec<Option<std::path::PathBuf>>) -> Self {
        self.drop_targets = targets;
        self
    }

    /// The empty part of the bar drags the window (a click there is `on_edit`'s).
    pub fn window_drag(mut self) -> Self {
        self.window_drag = true;
        self
    }

    /// A click anywhere in the bar that is not a clickable segment (the empty space, the
    /// padding, the chevrons, the current folder) calls this: it turns the path into a field.
    pub fn on_edit(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_edit = Some(Rc::new(handler));
        self
    }

    /// Called on a right press on any segment, the current folder's included.
    pub fn on_context_menu(
        mut self,
        handler: impl Fn(usize, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_context_menu = Some(Rc::new(handler));
        self
    }
}

/// The width of `text` in the window's text style.
fn text_width(window: &Window, text: &str, bold: bool) -> Pixels {
    if text.is_empty() {
        return Pixels::ZERO;
    }
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let mut run = style.to_run(text.len());
    if bold {
        run.font.weight = FontWeight::BOLD;
    }
    window
        .text_system()
        .layout_line(text, font_size, &[run], None)
        .width
}

/// How many leading segments fold into the "…" button so the rest fit `room`. `widths` are the
/// segments' own widths; the last is never folded (it clips instead).
fn folded_count(widths: &[Pixels], room: Pixels) -> usize {
    let between = metrics::CHEVRON_WIDTH + space::S4 + space::S4;
    let last = widths.len().saturating_sub(1);
    for start in 0..=last {
        let shown = &widths[start..];
        let mut total = shown.iter().fold(Pixels::ZERO, |sum, w| sum + *w)
            + between * shown.len().saturating_sub(1) as f32;
        if start > 0 {
            total += FOLD_BUTTON + between;
        }
        if total <= room {
            return start;
        }
    }
    last
}

impl RenderOnce for Breadcrumb {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::get(cx);
        let colors = theme.colors;
        let (appearance, edge, corner) = (theme.appearance, theme.edge(), theme.shape.radius_large);
        let reduced = motion::reduced(cx);
        let press =
            window.use_keyed_state("crumb-press", cx, |_, _| None::<gpui::Point<gpui::Pixels>>);
        let room = window.use_keyed_state("crumb-room", cx, |_, _| Pixels::ZERO);
        let fold_open = window.use_keyed_state("crumb-fold", cx, |_, _| false);
        let last = self.names.len().checked_sub(1);

        // Which segments fit: the room the bar was given last frame, less the edit zone.
        let room_now = *room.read(cx);
        let editable = self.window_drag;
        let pad = space::S4 + space::S4;
        let glyph = metrics::ICON_CAPTION + space::S4;
        let widths: Vec<Pixels> = self
            .names
            .iter()
            .enumerate()
            .map(|(depth, name)| {
                let archive = if self.archive_at == Some(depth) {
                    glyph
                } else {
                    Pixels::ZERO
                };
                text_width(window, name, Some(depth) == last) + pad + archive
            })
            .collect();
        let start = if room_now > Pixels::ZERO {
            let reserve = if editable { EDIT_ZONE } else { Pixels::ZERO };
            folded_count(&widths, (room_now - reserve).max(Pixels::ZERO))
        } else {
            0
        };
        if start == 0 && *fold_open.read(cx) {
            fold_open.update(cx, |open, _| *open = false);
        }

        let mut path = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S4)
            .flex_none()
            .min_w_0();

        let chevron = || {
            svg()
                .path(icon::CHEVRON)
                .w(metrics::CHEVRON_WIDTH)
                .h(metrics::CHEVRON_HEIGHT)
                .flex_none()
                .text_color(colors.ink3)
        };

        if start > 0 {
            let open = *fold_open.read(cx);
            let toggle = fold_open.clone();
            let close = fold_open.clone();
            let hidden: Vec<(usize, SharedString)> =
                self.names.iter().cloned().enumerate().take(start).collect();
            let on_select = Rc::clone(&self.on_select);
            let button = div()
                .id("crumb-fold")
                .flex_none()
                .w(FOLD_BUTTON)
                .flex()
                .justify_center()
                .rounded(radius::row())
                .text_color(if open { colors.ink } else { colors.ink3 })
                .when(open, |b| b.bg(colors.line))
                .cursor_pointer()
                .hover(|style| style.bg(colors.hover).text_color(colors.ink))
                .active(|style| style.bg(colors.line))
                .occlude()
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    toggle.update(cx, |open, _| *open = !*open);
                })
                .child("\u{2026}");
            let menu = open.then(|| {
                let mut list = div()
                    .id("crumb-fold-menu")
                    .occlude()
                    .absolute()
                    .top(px(30.))
                    .left_0()
                    .min_w(metrics::MENU_MIN_WIDTH)
                    .max_w(metrics::MENU_MAX_WIDTH)
                    .flex()
                    .flex_col()
                    .p(space::S4)
                    .bg(colors.raised)
                    .shadow(elevation::popover(appearance, &colors))
                    .rounded(corner)
                    .border_1()
                    .border_color(edge)
                    .text_color(colors.ink)
                    .text_size(text::SMALL.size)
                    .on_mouse_down_out(move |_, _, cx| {
                        close.update(cx, |open, _| *open = false);
                    });
                for (depth, name) in hidden {
                    let on_select = Rc::clone(&on_select);
                    let after = fold_open.clone();
                    list = list.child(
                        div()
                            .id(("crumb-hidden", depth))
                            .px(space::S8)
                            .py(space::S4)
                            .rounded(radius::row())
                            .truncate()
                            .cursor_pointer()
                            .hover(|style| style.bg(colors.field))
                            .active(|style| style.bg(colors.line))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                after.update(cx, |open, _| *open = false);
                                on_select(depth, window, cx);
                            })
                            .child(name),
                    );
                }
                let list: AnyElement = if reduced {
                    list.into_any_element()
                } else {
                    list.with_animation(
                        "crumb-fold-in",
                        Animation::new(motion::QUICK.duration),
                        |list, t| list.opacity(t),
                    )
                    .into_any_element()
                };
                deferred(list).with_priority(1)
            });
            path = path.child(div().relative().flex_none().child(button).children(menu));
        }

        for (depth, name) in self.names.into_iter().enumerate().skip(start) {
            if depth > start || start > 0 {
                path = path.child(chevron());
            }
            let context = self.on_context_menu.clone();
            let on_right = move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                if let Some(handler) = &context {
                    cx.stop_propagation();
                    handler(depth, event.position, window, cx);
                }
            };
            let name: AnyElement = if self.archive_at == Some(depth) {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S4)
                    .child(
                        svg()
                            .path(Glyph::Archive.path())
                            .size(metrics::ICON_CAPTION)
                            .flex_none()
                            .text_color(colors.ink3),
                    )
                    .child(name)
                    .into_any_element()
            } else {
                name.into_any_element()
            };
            let segment: AnyElement = if Some(depth) == last {
                let current = div()
                    .id(("crumb", depth))
                    .on_mouse_down(MouseButton::Right, on_right)
                    .min_w_0()
                    .px(space::S4)
                    .rounded(radius::row())
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .text_color(colors.ink)
                    .child(name);
                match self.drop_targets.get(depth).cloned().flatten() {
                    Some(target) => accept_drops(current, target).into_any_element(),
                    None => current.into_any_element(),
                }
            } else {
                let on_select = Rc::clone(&self.on_select);
                let link = div()
                    .id(("crumb", depth))
                    .flex_none()
                    .whitespace_nowrap()
                    .px(space::S4)
                    .rounded(radius::row())
                    .text_color(colors.ink3)
                    .cursor_pointer()
                    .hover(|style| style.text_color(colors.ink).bg(colors.hover))
                    .active(|style| style.bg(colors.line))
                    // A clickable segment must not count as part of the bar's drag area.
                    .occlude()
                    .on_mouse_down(MouseButton::Right, on_right)
                    .on_click(move |_, window, cx| {
                        // The click is the segment's, not the bar's.
                        cx.stop_propagation();
                        on_select(depth, window, cx);
                    })
                    .child(name);
                match self.drop_targets.get(depth).cloned().flatten() {
                    Some(target) => accept_drops(link, target).into_any_element(),
                    None => link.into_any_element(),
                }
            };
            path = path.child(segment);
        }

        // Measures the room the bar has inside its padding; a change draws the next frame again.
        let probe = {
            let room = room.clone();
            canvas(
                move |bounds, window, cx| {
                    if *room.read(cx) != bounds.size.width {
                        room.update(cx, |room, _| *room = bounds.size.width);
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        };

        let window_drag = self.window_drag;
        let on_edit = self.on_edit.clone();
        div()
            .id("crumb-bar")
            .when_some(on_edit, |bar, on_edit| {
                // A press that became a window drag is not a click: the drag cleared `press`.
                let press = press.clone();
                bar.on_click(move |_, window, cx| {
                    if press.update(cx, |origin, _| origin.take()).is_some() {
                        on_edit(window, cx);
                    }
                })
            })
            .when(window_drag, |bar| {
                // The empty part is a client area; a press that moves
                // past the drag threshold hands the window to the system (X3 items 6, 21).
                let press = press.clone();
                let start = press.clone();
                bar.occlude()
                    .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                        start.update(cx, |origin, _| *origin = Some(event.position));
                    })
                    .on_mouse_move(move |event, window, cx| {
                        if event.pressed_button != Some(MouseButton::Left) {
                            return;
                        }
                        let Some(origin) = *press.read(cx) else {
                            return;
                        };
                        let moved = event.position - origin;
                        if moved.x.abs().max(moved.y.abs()) > metrics::DRAG_THRESHOLD {
                            press.update(cx, |origin, _| *origin = None);
                            crate::platform::window_drag::begin(window);
                        }
                    })
            })
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .px(space::S8)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(probe)
                    .child(path),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits_folds_nothing() {
        let widths = [px(40.), px(40.), px(40.)];
        assert_eq!(folded_count(&widths, px(400.)), 0);
    }

    #[test]
    fn the_leading_segments_fold_until_the_rest_fit() {
        let widths = [px(100.); 6];
        let start = folded_count(&widths, px(300.));
        assert!(start > 0 && start < 5);
        // The last segment is never folded, however small the room.
        assert_eq!(folded_count(&widths, px(1.)), 5);
    }
}
