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

//! The customizer's surfaces (`x2-look-reach-preview.md` 2.6, decision Y4): the command bar in
//! edit mode, the palette sheet under it, and the small controls both the toolbar and the
//! sidebar editor use. The decisions live in `bar_items` and `state/sidebar_layout`; this file
//! only draws and forwards drops as [`Press::Edit`].
//!
//! The drag machinery is the one the pinned rows use (`on_drag` with a plain value,
//! `drag_over` for the target's look, `on_drop` per payload type).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, CursorStyle, Div, IntoElement, Pixels, Point, Render,
    SharedString, Stateful, Window, canvas, div, prelude::*, px, svg,
};

use crate::components::bar_items::{self, DragBarItem, DragTile, Item, Labels};
use crate::components::command_bar::{
    BarFacts, EditOp, Look, OnPress, Press, command_button, divider_line,
};
use crate::components::sidebar::tooltip;
use crate::state::dnd::drop_style;
use crate::theme::{
    Colors, Icon, Theme, metrics, motion,
    scale::{elevation, radius, size, space, text},
};

/// What follows the pointer while a bar item or a palette tile is dragged.
pub struct ItemGhost {
    pub icon: Option<Icon>,
    pub name: SharedString,
}

impl ItemGhost {
    pub fn of(item: Item) -> Self {
        Self {
            icon: match item {
                Item::Cmd(cmd) => Some(cmd.icon()),
                Item::Divider | Item::Space => None,
            },
            name: item.name().into(),
        }
    }
}

impl Render for ItemGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let colors = theme.colors;
        div()
            .flex()
            .items_center()
            .gap(space::S8)
            .px(space::S8)
            .h(size::BAR_BUTTON)
            .rounded(radius::row())
            .bg(colors.raised)
            .border_1()
            .border_color(colors.line)
            .shadow(elevation::popover(theme.appearance, &colors))
            .opacity(0.92)
            .text_size(text::BODY.size)
            .text_color(colors.ink)
            .children(self.icon.map(|icon| {
                svg()
                    .path(icon.path())
                    .size(metrics::ICON_SMALL)
                    .text_color(colors.ink)
            }))
            .child(self.name.clone())
    }
}

/// Runs `op` on the explorer through the bar's press handler.
fn send(on_press: &OnPress, op: EditOp, window: &mut Window, cx: &mut App) {
    on_press(Press::Edit(op), Point::default(), window, cx);
}

/// A text button of the sheet: Restore defaults, Done, a segment of "Show". `selected` is the
/// segment in use.
pub fn chip(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    selected: bool,
    colors: &Colors,
) -> Stateful<Div> {
    let (hover, pressed, ink) = (colors.hover, colors.field, colors.ink);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(size::CONTROL_SEGMENT)
        .px(space::S12)
        .rounded(radius::row())
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .text_size(text::BODY.size)
        .text_color(if selected { colors.ink } else { colors.ink2 })
        .when(selected, |chip| chip.bg(colors.field))
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .tab_stop(true)
        .focus(move |style| crate::theme::keyboard_only(style, |style| style.border_color(ink)))
        .child(label)
}

/// One item of the bar in edit mode: outlined, draggable, a drop target that takes the dragged
/// item before it, and a small button that removes it.
fn edit_item(
    index: usize,
    item: Item,
    body: AnyElement,
    colors: &Colors,
    on_press: &OnPress,
) -> Stateful<Div> {
    let (line, hover, ink3) = (colors.line, colors.hover, colors.ink3);
    let (insert, mv, remove) = (on_press.clone(), on_press.clone(), on_press.clone());
    let group = SharedString::from(format!("bar-edit-{index}"));
    div()
        .id(("bar-edit", index))
        .group(group.clone())
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(radius::row())
        .border_1()
        .border_color(line)
        .cursor(CursorStyle::OpenHand)
        .on_drag(DragBarItem { index, item }, move |drag, _, _, cx| {
            cx.new(|_| ItemGhost::of(drag.item))
        })
        .drag_over::<DragBarItem>(|style, _, _, cx| drop_style(style, cx))
        .drag_over::<DragTile>(|style, _, _, cx| drop_style(style, cx))
        .on_drop(move |drag: &DragBarItem, window, cx| {
            send(
                &mv,
                EditOp::Move {
                    from: drag.index,
                    to: index,
                },
                window,
                cx,
            );
        })
        .on_drop(move |drag: &DragTile, window, cx| {
            send(
                &insert,
                EditOp::Insert {
                    item: drag.item,
                    at: index,
                },
                window,
                cx,
            );
        })
        .hover(move |style| style.bg(hover))
        .tooltip(move |_, cx| tooltip(item.name().into(), cx))
        .child(body)
        .child(
            div()
                .id(("bar-edit-remove", index))
                .absolute()
                .top(px(-5.))
                .right(px(-5.))
                .flex()
                .items_center()
                .justify_center()
                .size(px(14.))
                .rounded_full()
                .bg(colors.raised)
                .border_1()
                .border_color(line)
                .cursor_pointer()
                .opacity(0.0)
                .group_hover(group, |style| style.opacity(1.0))
                .tab_stop(true)
                .focus(move |style| style.opacity(1.0))
                .tooltip(|_, cx| tooltip("Remove from the toolbar".into(), cx))
                .child(
                    svg()
                        .path(Icon::CloseSmall.path())
                        .size(px(8.))
                        .text_color(ink3),
                )
                .on_click(move |_: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    send(&remove, EditOp::Remove(index), window, cx);
                }),
        )
}

/// The bar in edit mode: each item with a light outline that takes drags, wrapping onto more
/// lines when it must, and room at the end that takes a drop at the end of the list.
pub fn edit_bar(facts: &BarFacts, look: Look<'_>, colors: Colors, on_press: OnPress) -> Div {
    let mut row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .flex_none()
        .items_center()
        .w_full()
        .min_h(look.height)
        .px(space::S8)
        .py(space::S4)
        .gap(space::S8);
    for (index, item) in look.items.iter().enumerate() {
        let body = match item {
            Item::Cmd(cmd) => {
                command_button(*cmd, facts, look.labels, colors, on_press.clone(), false)
                    .into_any_element()
            }
            Item::Divider => div()
                .flex()
                .items_center()
                .justify_center()
                .h(size::BAR_BUTTON)
                .w(space::S24)
                .child(divider_line(colors).mx(px(0.)))
                .into_any_element(),
            Item::Space => div()
                .flex()
                .items_center()
                .justify_center()
                .h(size::BAR_BUTTON)
                .min_w(space::S48)
                .px(space::S8)
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child("Space")
                .into_any_element(),
        };
        row = row.child(edit_item(index, *item, body, &colors, &on_press));
    }
    let (insert, mv) = (on_press.clone(), on_press);
    let end = look.items.len();
    row.child(
        div()
            .id("bar-edit-end")
            .flex_1()
            .min_w(space::S48)
            .h(size::BAR_BUTTON)
            .rounded(radius::row())
            .drag_over::<DragBarItem>(|style, _, _, cx| drop_style(style, cx))
            .drag_over::<DragTile>(|style, _, _, cx| drop_style(style, cx))
            .on_drop(move |drag: &DragBarItem, window, cx| {
                send(
                    &mv,
                    EditOp::Move {
                        from: drag.index,
                        to: end,
                    },
                    window,
                    cx,
                );
            })
            .on_drop(move |drag: &DragTile, window, cx| {
                send(
                    &insert,
                    EditOp::Insert {
                        item: drag.item,
                        at: end,
                    },
                    window,
                    cx,
                );
            }),
    )
}

/// The palette under the bar: every command as a tile, the choice of words, Restore defaults and
/// Done. Dropping a bar item on it takes the item off the bar.
pub fn toolbar_sheet(
    items: &[Item],
    labels: Labels,
    colors: Colors,
    on_press: OnPress,
    measured: Rc<Cell<Pixels>>,
) -> AnyElement {
    let remove = on_press.clone();
    let mut tiles = div().flex().flex_row().flex_wrap().gap(space::S8);
    for (index, tile) in bar_items::palette().into_iter().enumerate() {
        let used = bar_items::in_use(items, tile);
        let add = on_press.clone();
        let ink = if used { colors.ink3 } else { colors.ink };
        let (hover, line, field) = (colors.hover, colors.line, colors.field);
        let element = div()
            .id(("bar-tile", index))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(space::S4)
            .w(px(84.))
            .h(px(56.))
            .rounded(radius::row())
            .border_1()
            .border_color(line)
            .text_size(text::SMALL.size)
            .text_color(ink)
            .when_some(
                match tile {
                    Item::Cmd(cmd) => Some(cmd.icon()),
                    _ => None,
                },
                |tile_box, icon| {
                    tile_box.child(
                        svg()
                            .path(icon.path())
                            .size(metrics::ICON_SMALL)
                            .text_color(ink),
                    )
                },
            )
            .when(matches!(tile, Item::Divider), |tile_box| {
                tile_box.child(divider_line(colors).mx(px(0.)))
            })
            .when(matches!(tile, Item::Space), |tile_box| {
                tile_box.child(div().w(space::S24).h(px(2.)).rounded_full().bg(colors.ink3))
            })
            .child(div().max_w_full().truncate().child(tile.short_name()));
        tiles = tiles.child(if used {
            // Already on the bar: a command is there once. Dragging it from the bar moves it.
            element
                .opacity(0.5)
                .tooltip(|_, cx| tooltip("Already on the toolbar".into(), cx))
                .into_any_element()
        } else {
            element
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .active(move |style| style.bg(field))
                .tab_stop(true)
                .focus(move |style| {
                    crate::theme::keyboard_only(style, |style| style.border_color(ink))
                })
                .tooltip(move |_, cx| tooltip(format!("Add {}", tile.name()).into(), cx))
                .on_drag(DragTile { item: tile }, move |drag, _, _, cx| {
                    cx.new(|_| ItemGhost::of(drag.item))
                })
                .on_click(move |_: &ClickEvent, window, cx| {
                    send(
                        &add,
                        EditOp::Insert {
                            item: tile,
                            at: usize::MAX,
                        },
                        window,
                        cx,
                    );
                })
                .into_any_element()
        });
    }
    let mut words = div().flex().flex_row().items_center().gap(space::S4);
    for choice in Labels::ALL {
        let press = on_press.clone();
        words = words.child(
            chip(
                ("bar-labels", choice as usize),
                choice.title(),
                choice == labels,
                &colors,
            )
            .on_click(move |_: &ClickEvent, window, cx| {
                send(&press, EditOp::Labels(choice), window, cx);
            }),
        );
    }
    let (restore, done) = (on_press.clone(), on_press);
    let sheet = div()
        .id("bar-sheet")
        .flex()
        .flex_col()
        .flex_none()
        .w_full()
        .gap(space::S12)
        .px(space::S16)
        .py(space::S12)
        .border_b_1()
        .border_color(colors.line)
        .bg(colors.raised)
        .text_size(text::BODY.size)
        .text_color(colors.ink)
        .drag_over::<DragBarItem>(|style, _, _, cx| drop_style(style, cx))
        .on_drop(move |drag: &DragBarItem, window, cx| {
            send(&remove, EditOp::Remove(drag.index), window, cx);
        })
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(space::S8)
                .child(
                    div()
                        .font_weight(text::SMALL_BOLD.weight)
                        .child("Customize toolbar"),
                )
                .child(div().flex_1())
                .child(div().text_color(colors.ink3).child("Show"))
                .child(words),
        )
        .child(tiles)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(space::S8)
                .child(
                    chip("bar-restore", "Restore defaults", false, &colors).on_click(
                        move |_: &ClickEvent, window, cx| {
                            send(&restore, EditOp::Restore, window, cx)
                        },
                    ),
                )
                .child(
                    div()
                        .flex_1()
                        .text_size(text::SMALL.size)
                        .text_color(colors.ink3)
                        .child("Drag tiles onto the bar. Drag a button here to remove it."),
                )
                .child(
                    chip("bar-done", "Done", false, &colors)
                        .bg(colors.field)
                        .on_click(move |_: &ClickEvent, window, cx| {
                            send(&done, EditOp::Done, window, cx);
                        }),
                ),
        );
    // The height the sheet lays out in, for the reveal; a change draws the next frame again.
    sheet
        .relative()
        .child(
            canvas(
                move |bounds, window, _| {
                    if measured.replace(bounds.size.height) != bounds.size.height {
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .into_any_element()
}

/// `content` in a box whose height follows `reveal` (full is `full`), clipped, fading under
/// reduced motion; `None` for a motion that is over draws `content` as it is.
pub fn reveal_box(content: AnyElement, full: Pixels, reveal: Option<motion::Reveal>) -> AnyElement {
    match reveal {
        Some(reveal) => div()
            .w_full()
            .flex_none()
            .overflow_hidden()
            .h(Pixels::from(f32::from(full) * reveal.extent))
            .opacity(reveal.opacity)
            .child(content)
            .into_any_element(),
        None => content,
    }
}
