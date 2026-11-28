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

//! The tab strip: the window's tabs and the `+` button (y1 item 14).
//!
//! The strip only draws. The window owns the tabs ([`crate::state::tabs::Tabs`]) and pushes what
//! to show through [`TabStrip::set_items`]; a click comes back as a [`TabRequest`].
//!
//! Every tab is `occlude`d: the row's drag layer (see `caption_drag`) comes first in paint order
//! and would otherwise take the click.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use gpui::{
    AnimationExt, ClickEvent, Context, Div, EventEmitter, IntoElement, MouseButton, MouseDownEvent,
    MouseUpEvent, Render, SharedString, Stateful, Window, div, prelude::*, px, svg,
};

use crate::assets::icon;
use crate::state::tabs::TabId;
use crate::theme::{
    Colors, Theme, metrics, motion,
    scale::{radius, size, space},
};

/// One tab as the strip shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabItem {
    /// The tab's identity; its element ids and animations follow it.
    pub id: TabId,
    /// The name of the folder the tab shows.
    pub title: SharedString,
    /// Whether this is the tab the window shows.
    pub active: bool,
}

/// What the user asked of the strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabRequest {
    /// The `+` button.
    New,
    /// A click on a tab.
    Activate(TabId),
    /// The close button or a middle click.
    Close(TabId),
}

impl EventEmitter<TabRequest> for TabStrip {}

/// The tabs and the `+` button.
pub struct TabStrip {
    items: Vec<TabItem>,
    /// Per tab, whether the pointer is over it; absent until it first was, so a tab at rest does
    /// not play a fade-out at start.
    hover: HashMap<TabId, bool>,
    /// Tabs whose active state changed since they appeared: only these animate it.
    switched: HashSet<TabId>,
    /// Tabs that appeared after the first set: only these grow in.
    fresh: HashMap<TabId, Instant>,
    started: bool,
}

impl TabStrip {
    /// A strip with no tabs yet.
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            hover: HashMap::new(),
            switched: HashSet::new(),
            fresh: HashMap::new(),
            started: false,
        }
    }

    /// Shows `items`. A tab not seen before grows in (except the first set, which is the start);
    /// a tab whose active state changed fades it.
    pub fn set_items(&mut self, items: Vec<TabItem>, cx: &mut Context<Self>) {
        if items == self.items {
            return;
        }
        for item in &items {
            let before = self.items.iter().find(|have| have.id == item.id);
            match before {
                None if self.started => {
                    self.fresh.insert(item.id, Instant::now());
                }
                Some(have) if have.active != item.active => {
                    self.switched.insert(item.id);
                }
                _ => {}
            }
        }
        let live: HashSet<TabId> = items.iter().map(|item| item.id).collect();
        self.hover.retain(|id, _| live.contains(id));
        self.switched.retain(|id| live.contains(id));
        self.fresh.retain(|id, _| live.contains(id));
        self.started = true;
        self.items = items;
        cx.notify();
    }

    /// One tab.
    fn tab(
        &self,
        item: &TabItem,
        colors: Colors,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = item.id;
        let hover = self.hover.get(&id).copied();
        let hovered = hover == Some(true);
        let animation = motion::timing_for(motion::QUICK, reduced).animation();

        // The active fill: a layer of its own, so the pointer's hover state and the animation
        // never share an element id (see `window_control`).
        let fill = colors.field;
        let active = item.active;
        let active_layer = div().id(("tab-active", id.0)).absolute().size_full();
        let active_layer = if self.switched.contains(&id) {
            active_layer
                .with_animation(
                    (SharedString::from("tab-active-fade"), usize::from(active)),
                    animation.clone(),
                    move |layer, t| layer.bg(fill.opacity(if active { t } else { 1.0 - t })),
                )
                .into_any_element()
        } else {
            active_layer
                .bg(fill.opacity(if active { 1.0 } else { 0.0 }))
                .into_any_element()
        };
        let hover_fill = colors.hover;
        let hover_layer = match hover {
            Some(over) => div()
                .id(("tab-hover", id.0))
                .absolute()
                .size_full()
                .with_animation(
                    (SharedString::from("tab-hover-fade"), usize::from(over)),
                    animation,
                    move |layer, t| layer.bg(hover_fill.opacity(if over { t } else { 1.0 - t })),
                )
                .into_any_element(),
            None => div().into_any_element(),
        };

        let group = SharedString::from(format!("tab-{}", id.0));
        let close_visible = active || hovered;
        let close = div()
            .id(("tab-close", id.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(size::TAB_CLOSE)
            .rounded(radius::row())
            .cursor_pointer()
            .hover(|style| style.bg(colors.field))
            // A press here is not a press on the tab: it would activate the tab being closed.
            .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                cx.emit(TabRequest::Close(id));
            }))
            .child(
                svg()
                    .path(icon::CLOSE)
                    .size(metrics::ICON_CAPTION)
                    .text_color(colors.ink2),
            );

        div()
            .id(("tab", id.0))
            .group(group)
            .relative()
            .flex()
            .flex_row()
            .flex_shrink()
            .items_center()
            .gap(space::S8)
            .w(size::TAB_WIDTH)
            .min_w(size::TAB_WIDTH_MIN)
            .h(size::CONTROL)
            .pl(space::S12)
            .pr(space::S4)
            .rounded(radius::row())
            .overflow_hidden()
            .cursor_pointer()
            .occlude()
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                this.hover.insert(id, *over);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _: &MouseDownEvent, _, cx| {
                    cx.emit(TabRequest::Activate(id));
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |_, _: &MouseUpEvent, _, cx| {
                    cx.emit(TabRequest::Close(id));
                }),
            )
            .child(active_layer)
            .child(hover_layer)
            .child(
                svg()
                    .path(icon::FOLDER)
                    .size(metrics::ICON_SMALL)
                    .flex_none()
                    .text_color(if active { colors.ink } else { colors.ink2 }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if active { colors.ink } else { colors.ink2 })
                    .child(item.title.clone()),
            )
            // Absent, not transparent, while hidden: a button nobody can see takes no click.
            .child(if close_visible {
                close.into_any_element()
            } else {
                div().flex_none().size(size::TAB_CLOSE).into_any_element()
            })
    }
}

impl Default for TabStrip {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for TabStrip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let reduced = motion::reduced(cx);
        let grow = motion::timing_for(motion::STANDARD, reduced).animation();
        let mut row = div()
            .flex()
            .flex_row()
            .flex_shrink()
            .min_w_0()
            .items_center()
            .gap(space::S4);
        for item in &self.items {
            let tab = self.tab(item, colors, reduced, cx);
            // A new tab grows in from nothing. The key is the tab's own, so the element ids under
            // it stay the same for its life.
            let growing = self.fresh.get(&item.id).is_some_and(|since| {
                since.elapsed() <= motion::STANDARD.duration.saturating_mul(2)
            });
            row = row.child(if growing {
                div()
                    .flex()
                    .flex_row()
                    .flex_shrink()
                    .overflow_hidden()
                    .child(tab)
                    .with_animation(("tab-grow", item.id.0), grow.clone(), |frame, t| {
                        frame
                            .w(px(motion::lerp(0.0, f32::from(size::TAB_WIDTH), t)))
                            .opacity(t)
                    })
                    .into_any_element()
            } else {
                tab.into_any_element()
            });
        }
        row.child(
            div()
                .id("tab-new")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(size::TAB_NEW)
                .rounded(radius::row())
                .cursor_pointer()
                .occlude()
                .hover(|style| style.bg(colors.hover))
                .active(|style| style.bg(colors.field))
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(TabRequest::New)))
                .child(
                    svg()
                        .path(icon::PLUS)
                        .size(metrics::ICON_SMALL)
                        .text_color(colors.ink2),
                ),
        )
    }
}
