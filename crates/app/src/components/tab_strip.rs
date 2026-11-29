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
//! The strip draws and handles the pointer; the window owns the tabs
//! ([`crate::state::tabs::Tabs`]) and pushes what to show through [`TabStrip::set_items`]. What
//! the user asked for comes back as a [`TabRequest`].
//!
//! Every tab is `occlude`d: the row's drag layer (see `caption_drag`) comes first in paint order
//! and would otherwise take the click.
//!
//! **Motion.** One plate slides between tabs on a switch. A new tab grows in and a closed one
//! shrinks out. While a tab is dragged, a placeholder holds its slot (and collapses when the tab
//! is torn off), the others slide aside, and on release the tab settles into its slot. Every
//! movement honours reduced motion.
//!
//! **Dragging.** A press on a tab becomes a drag after `DRAG_START` pixels. The strip follows the
//! pointer with window-level listeners (the platform keeps sending moves and the release while
//! the button is down, also outside the window), so a drag can leave the strip. Past
//! `TEAR_DISTANCE` above or below it the drag is a tear-off; the release then asks the window to
//! make a window or to merge the tab into another one ([`TabRequest::Drop`]). A window cannot be
//! made under the pointer mid-drag (the pointer belongs to this window until the release), so it
//! is made on release.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnimationExt, AnyElement, AnyWindowHandle, Bounds, ClickEvent, Context, Div, Entity,
    EventEmitter, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, ScrollWheelEvent, SharedString, Stateful, Window, anchored, canvas, deferred,
    div, point, prelude::*, px, svg,
};

use crate::assets::icon;
use crate::components::tab_ghost::{self, TabGhost};
use crate::platform::tab_ghost as ghost_window;
use crate::state::tab_drag::{DRAG_START, ghost_origin, lefts, slot_for, torn};
use crate::state::tab_scroll::{self, WheelStep};
use crate::state::tabs::TabId;
use crate::theme::{
    Colors, Icon, Theme, metrics,
    motion::{self, Tween},
    scale::{elevation, radius, size, space, text},
};

/// How near a viewport edge a dragged tab scrolls the strip, and how often it steps.
const EDGE_ZONE: f32 = 24.0;
const EDGE_PERIOD: Duration = Duration::from_millis(300);

/// The strip's height: from the row's top padding down to its bottom edge, so the active plate
/// joins the toolbar below and the viewport's clip does not cut that join.
fn strip_height() -> f32 {
    (f32::from(size::TAB_BAR) + f32::from(size::CONTROL)) / 2.0
}

/// One tab as the strip shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabItem {
    /// The tab's identity; its element ids and animations follow it.
    pub id: TabId,
    /// The name of the folder the tab shows.
    pub title: SharedString,
    /// Whether this is the tab the window shows.
    pub active: bool,
    /// The folder's own icon (Home, Documents, a drive, ...); `None` is the plain folder.
    pub icon: Option<Icon>,
}

/// What the user asked of the strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TabRequest {
    /// The `+` button.
    New,
    /// A click on a tab.
    Activate(TabId),
    /// The close button or a middle click.
    Close(TabId),
    /// A dragged tab crossed into another slot.
    Move(TabId, usize),
    /// A drag ended away from the strip.
    Drop {
        /// The tab dragged.
        id: TabId,
        /// The pointer, in this window's coordinates (outside them when it left the window).
        at: Point<Pixels>,
        /// Where on the tab the pointer held it, from the tab's top left.
        grab: Point<Pixels>,
        /// Whether it ended past the tear-off distance.
        torn: bool,
    },
    /// Context menu: a copy of the tab next to it.
    Duplicate(TabId),
    /// Context menu: the tab into a window of its own.
    ToNewWindow(TabId),
    /// Context menu: every tab but this one.
    CloseOthers(TabId),
    /// Context menu: the tabs right of this one.
    CloseRight(TabId),
}

impl EventEmitter<TabRequest> for TabStrip {}

/// A value moving from `from` to `to`.
#[derive(Debug, Clone, Copy)]
struct Ease {
    from: f32,
    to: f32,
    tween: Tween,
}

impl Ease {
    fn new(from: f32, to: f32, reduced: bool) -> Self {
        Self {
            from,
            to,
            tween: Tween::new(
                Instant::now(),
                motion::timing_for(motion::STANDARD, reduced),
            ),
        }
    }

    fn at(&self, now: Instant) -> f32 {
        self.tween
            .at(now)
            .map_or(self.to, |t| motion::lerp(self.from, self.to, t))
    }

    fn running(&self, now: Instant) -> bool {
        self.tween.at(now).is_some()
    }
}

/// Left and width inside the strip.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Span {
    left: f32,
    width: f32,
}

/// The plate under the active tab sliding from where it was.
#[derive(Debug, Clone, Copy)]
struct Plate {
    from: Span,
    tween: Tween,
}

/// A tab on its way out.
struct Closing {
    title: SharedString,
    icon: Option<Icon>,
    /// The slot it left, so it shrinks where it was.
    at: usize,
    width: f32,
    since: Instant,
}

/// Where the tabs were drawn last frame.
#[derive(Default)]
struct Layout {
    strip: Bounds<Pixels>,
    /// The clip the tabs scroll in.
    viewport: Bounds<Pixels>,
    /// The row of tabs inside it, shifted left by the scroll.
    content: Bounds<Pixels>,
    tabs: HashMap<TabId, Bounds<Pixels>>,
}

/// A button went down on a tab and has not been released.
struct Press {
    id: TabId,
    down: Point<Pixels>,
    grab: Point<Pixels>,
}

/// A tab being dragged.
struct Drag {
    id: TabId,
    pointer: Point<Pixels>,
    grab: Point<Pixels>,
    width: f32,
    /// How much of its slot is held open: 1 in the strip, 0 once torn off.
    open: Ease,
    torn: bool,
    /// Whether the pointer is outside the window: the lifted tab is then a window of its own.
    outside: bool,
    /// The slot it was lifted from, for Esc.
    origin: usize,
}

/// The window that follows the pointer while the tab is outside its window (item 6).
struct Ghost {
    window: AnyWindowHandle,
    view: Entity<TabGhost>,
    hwnd: ghost_window::Handle,
    /// Whether it is on screen.
    shown: bool,
    /// Where its top left was put last (physical screen pixels).
    placed: Option<(i32, i32)>,
    /// A trace of the moves (rule 5): how many, the time they took together, the longest.
    moves: u32,
    spent: Duration,
    worst: Duration,
}

/// Where the overflowing strip is scrolled to: always a snap point, reached by a tween.
#[derive(Debug, Clone, Copy, Default)]
struct Scroll {
    to: f32,
    ease: Option<Ease>,
}

impl Scroll {
    fn at(&self, now: Instant) -> f32 {
        self.ease.map_or(self.to, |ease| ease.at(now))
    }
}

/// The tabs and the `+` button.
pub struct TabStrip {
    items: Vec<TabItem>,
    /// Per tab, whether the pointer is over it; absent until it first was, so a tab at rest does
    /// not play a fade-out at start.
    hover: HashMap<TabId, bool>,
    /// Tabs that appeared after the first set: only these grow in.
    fresh: HashMap<TabId, Instant>,
    closing: Vec<Closing>,
    /// Tabs on their way to their place, as the distance they still have to go.
    slides: HashMap<TabId, Ease>,
    plate: Option<Plate>,
    /// Where the plate was drawn last, to start the next slide from.
    shown: Option<Span>,
    layout: Rc<RefCell<Layout>>,
    press: Option<Press>,
    drag: Option<Drag>,
    /// The window under the lifted tab once it has left its window, and whether one is being made.
    ghost: Option<Ghost>,
    ghost_pending: bool,
    /// Esc while a tab is lifted puts it back; held for the drag only.
    escape: Option<gpui::Subscription>,
    /// Where the ghost's top left belongs for the pointer now (physical screen pixels).
    ghost_at: Option<(i32, i32)>,
    menu: Option<(TabId, Point<Pixels>)>,
    scroll: Scroll,
    /// The arrows' presence, 0 (none) to 1 (both shown).
    arrows: Ease,
    /// Whether the tabs are past their least width and the strip scrolls.
    overflow: bool,
    wheel: WheelStep,
    /// The active tab changed: scroll it into view once the arrows have settled.
    reveal: bool,
    /// When a dragged tab last scrolled the strip at an edge.
    edge_at: Option<Instant>,
    reduced: bool,
    /// Whether the last frame was still moving: one frame more follows, to measure the rest.
    was_busy: bool,
    started: bool,
}

impl TabStrip {
    /// A strip with no tabs yet.
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            hover: HashMap::new(),
            fresh: HashMap::new(),
            closing: Vec::new(),
            slides: HashMap::new(),
            plate: None,
            shown: None,
            layout: Rc::new(RefCell::new(Layout::default())),
            press: None,
            drag: None,
            ghost: None,
            ghost_pending: false,
            escape: None,
            ghost_at: None,
            menu: None,
            scroll: Scroll::default(),
            arrows: Ease::new(0.0, 0.0, true),
            overflow: false,
            wheel: WheelStep::default(),
            reveal: false,
            edge_at: None,
            reduced: false,
            was_busy: false,
            started: false,
        }
    }

    /// The width of tab `id` as drawn last frame.
    fn width_of(&self, id: TabId) -> f32 {
        self.layout.borrow().tabs.get(&id).map_or_else(
            || f32::from(size::TAB_WIDTH),
            |bounds| f32::from(bounds.size.width),
        )
    }

    /// The slot a tab dropped at window x `x` would take: tabs whose middle is left of it.
    pub fn slot_at(&self, x: Pixels) -> usize {
        let layout = self.layout.borrow();
        self.items
            .iter()
            .filter(|item| {
                layout
                    .tabs
                    .get(&item.id)
                    .is_some_and(|bounds| bounds.origin.x + bounds.size.width / 2.0 < x)
            })
            .count()
    }

    /// Shows `items`. A tab not seen before grows in (except the first set, which is the start);
    /// one that went shrinks out; the others slide to a new order; the plate follows the active
    /// tab.
    pub fn set_items(&mut self, items: Vec<TabItem>, cx: &mut Context<Self>) {
        if items == self.items {
            return;
        }
        let now = Instant::now();
        let animate = self.started && !self.reduced;
        if animate {
            for item in &items {
                if !self.items.iter().any(|have| have.id == item.id) {
                    self.fresh.insert(item.id, now);
                }
            }
            for (at, have) in self.items.iter().enumerate() {
                if !items.iter().any(|item| item.id == have.id) {
                    let width = self.width_of(have.id);
                    self.closing.push(Closing {
                        title: have.title.clone(),
                        icon: have.icon,
                        at,
                        width,
                        since: now,
                    });
                }
            }
            self.slide_to_order(&items, now);
            let was = self
                .items
                .iter()
                .find(|have| have.active)
                .map(|have| have.id);
            let is = items.iter().find(|item| item.active).map(|item| item.id);
            if was != is
                && let Some(from) = self.shown
            {
                self.plate = Some(Plate {
                    from,
                    tween: Tween::new(now, motion::timing_for(motion::QUICK, false)),
                });
            }
        }
        let active = |items: &[TabItem]| items.iter().find(|item| item.active).map(|item| item.id);
        if active(&self.items) != active(&items) {
            self.reveal = true;
        }
        let live: HashSet<TabId> = items.iter().map(|item| item.id).collect();
        self.hover.retain(|id, _| live.contains(id));
        self.fresh.retain(|id, _| live.contains(id));
        self.slides.retain(|id, _| live.contains(id));
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| !live.contains(&drag.id))
        {
            self.drag = None;
            self.escape = None;
            self.close_ghost(cx);
        }
        if self
            .press
            .as_ref()
            .is_some_and(|press| !live.contains(&press.id))
        {
            self.press = None;
        }
        if self.menu.is_some_and(|(id, _)| !live.contains(&id)) {
            self.menu = None;
        }
        self.started = true;
        self.items = items;
        cx.notify();
    }

    /// Tabs that stay but change slot slide from the old one. The dragged tab is the pointer's.
    fn slide_to_order(&mut self, items: &[TabItem], now: Instant) {
        let kept: Vec<TabId> = self
            .items
            .iter()
            .map(|item| item.id)
            .filter(|id| items.iter().any(|item| item.id == *id))
            .collect();
        let after: Vec<TabId> = items
            .iter()
            .map(|item| item.id)
            .filter(|id| kept.contains(id))
            .collect();
        if kept == after {
            return;
        }
        let gap = f32::from(space::S4);
        let place = |order: &[TabId]| -> HashMap<TabId, f32> {
            let widths: Vec<f32> = order.iter().map(|id| self.width_of(*id)).collect();
            order.iter().copied().zip(lefts(&widths, gap)).collect()
        };
        let (before, now_at) = (place(&kept), place(&after));
        let dragged = self.drag.as_ref().map(|drag| drag.id);
        for id in after {
            if Some(id) == dragged {
                continue;
            }
            let carried = self.slides.get(&id).map_or(0.0, |ease| ease.at(now));
            let jump = before[&id] - now_at[&id];
            if jump.abs() > 0.5 {
                self.slides
                    .insert(id, Ease::new(carried + jump, 0.0, false));
            }
        }
    }

    // ---- the pointer ---------------------------------------------------------------------

    fn pointer_pressed(&mut self, id: TabId, at: Point<Pixels>) {
        let origin = self
            .layout
            .borrow()
            .tabs
            .get(&id)
            .map_or(at, |bounds| bounds.origin);
        self.press = Some(Press {
            id,
            down: at,
            grab: point(at.x - origin.x, at.y - origin.y),
        });
    }

    fn pointer_moved(&mut self, at: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if self.drag.is_none()
            && let Some(press) = &self.press
        {
            let (dx, dy) = (
                f32::from(at.x - press.down.x),
                f32::from(at.y - press.down.y),
            );
            if dx.hypot(dy) < DRAG_START {
                return;
            }
            self.drag = Some(Drag {
                id: press.id,
                pointer: at,
                grab: press.grab,
                width: self.width_of(press.id),
                open: Ease::new(1.0, 1.0, self.reduced),
                torn: false,
                outside: false,
                origin: self
                    .items
                    .iter()
                    .position(|item| item.id == press.id)
                    .unwrap_or(0),
            });
            // The window-level key listener is not on the focus path, so ask for every keystroke.
            self.escape = Some(cx.observe_keystrokes(|strip, event, _, cx| {
                if event.keystroke.key == "escape" {
                    strip.cancel_drag(cx);
                }
            }));
        }
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        drag.pointer = at;
        let strip = self.layout.borrow().strip;
        let top = f32::from(strip.origin.y);
        let bottom = top + f32::from(strip.size.height);
        // Out of the window the tab is a window of its own: that is a tear-off however near the
        // strip's row the pointer left.
        let outside = Self::is_outside(at, window);
        drag.outside = outside;
        let now_torn = torn(f32::from(at.y), top, bottom) || outside;
        if now_torn != drag.torn {
            let from = drag.open.at(Instant::now());
            drag.open = Ease::new(from, if now_torn { 0.0 } else { 1.0 }, self.reduced);
            drag.torn = now_torn;
        }
        if !drag.torn
            && let Some(index) = self.items.iter().position(|item| item.id == drag.id)
        {
            let widths: Vec<f32> = self
                .items
                .iter()
                .map(|item| {
                    if item.id == drag.id {
                        drag.width
                    } else {
                        self.width_of(item.id)
                    }
                })
                .collect();
            // Relative to the row of tabs, which the scroll has shifted.
            let left = f32::from(at.x - drag.grab.x - self.layout.borrow().content.origin.x);
            let slot = slot_for(&widths, f32::from(space::S4), index, left);
            if slot != index {
                cx.emit(TabRequest::Move(drag.id, slot));
            }
        }
        self.follow(&drag, window, cx);
        self.drag = Some(drag);
        cx.notify();
    }

    /// Whether `at` (window coordinates) is outside the window's content.
    fn is_outside(at: Point<Pixels>, window: &Window) -> bool {
        let viewport = window.viewport_size();
        at.x < Pixels::ZERO
            || at.y < Pixels::ZERO
            || at.x > viewport.width
            || at.y > viewport.height
    }

    /// Keeps the window under the lifted tab with the pointer: made (hidden) once the tab is torn
    /// off, shown while the pointer is outside the window, hidden when it comes back.
    fn follow(&mut self, drag: &Drag, window: &Window, cx: &mut Context<Self>) {
        if !ghost_window::supported() || !drag.torn {
            return;
        }
        // The window's top left so that the plate sits where the tab was held, in physical pixels.
        let bounds = window.bounds();
        let scale = window.scale_factor();
        let target = ghost_origin(
            (f32::from(bounds.origin.x), f32::from(bounds.origin.y)),
            (f32::from(drag.pointer.x), f32::from(drag.pointer.y)),
            (f32::from(drag.grab.x), f32::from(drag.grab.y)),
            tab_ghost::margin(),
            scale,
        );
        self.ghost_at = Some(target);
        let Some(ghost) = self.ghost.as_mut() else {
            if !self.ghost_pending {
                self.open_ghost(drag, bounds.origin, scale, cx);
            }
            return;
        };
        if drag.outside {
            if !ghost.shown {
                ghost.view.update(cx, |view, cx| view.show(cx));
            }
            if !ghost.shown || ghost.placed != Some(target) {
                Self::place_ghost(ghost.hwnd, target, !ghost.shown, cx);
                ghost.shown = true;
                ghost.placed = Some(target);
            }
        } else if ghost.shown {
            let hwnd = ghost.hwnd;
            cx.spawn(async move |this, cx| {
                if Self::still_ghost(&this, hwnd, cx) {
                    ghost_window::hide(hwnd);
                }
            })
            .detach();
            ghost.shown = false;
            ghost.placed = None;
        }
    }

    /// Whether the strip still holds the ghost window `hwnd`: a native call made later from a task
    /// must not reach a window that has gone, whose handle the system may give to another.
    fn still_ghost(
        this: &gpui::WeakEntity<Self>,
        hwnd: ghost_window::Handle,
        cx: &mut gpui::AsyncApp,
    ) -> bool {
        this.update(cx, |strip, _| {
            strip.ghost.as_ref().is_some_and(|ghost| ghost.hwnd == hwnd)
        })
        .unwrap_or(false)
    }

    /// Moves (and, first time, shows) the ghost's window, timed (rule 5). The system sends the
    /// window move and size messages at once and GPUI answers them by borrowing the app, which is
    /// borrowed while an event is handled: so the call is made from a task, outside the event.
    fn place_ghost(hwnd: ghost_window::Handle, at: (i32, i32), show: bool, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if !Self::still_ghost(&this, hwnd, cx) {
                return;
            }
            let started = Instant::now();
            ghost_window::place(hwnd, at.0, at.1, show);
            let took = started.elapsed();
            this.update(cx, |strip, _| {
                if let Some(ghost) = strip.ghost.as_mut() {
                    ghost.moves += 1;
                    ghost.spent += took;
                    ghost.worst = ghost.worst.max(took);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Makes the ghost's window, hidden, off this event: it is opened and made non-activating
    /// before it is first shown (see `platform::tab_ghost`).
    fn open_ghost(
        &mut self,
        drag: &Drag,
        origin: Point<Pixels>,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.items.iter().find(|item| item.id == drag.id) else {
            return;
        };
        self.ghost_pending = true;
        let (title, icon, width) = (item.title.clone(), item.icon, drag.width);
        let margin = px(tab_ghost::margin());
        let at = point(
            origin.x + drag.pointer.x - drag.grab.x - margin,
            origin.y + drag.pointer.y - drag.grab.y - margin,
        );
        // GPUI gives a window that is not shown yet its default size: set the real one (physical
        // pixels, on the monitor the drag began on) along with the style.
        let logical = TabGhost::window_size(width);
        let physical = (
            (f32::from(logical.width) * scale).round() as i32,
            (f32::from(logical.height) * scale).round() as i32,
        );
        let this = cx.entity();
        cx.defer(move |cx| {
            let made = TabGhost::open(cx, at, title, icon, width).and_then(|(handle, view)| {
                let hwnd = handle
                    .update(cx, |_, window, _| ghost_window::handle_of(window))
                    .ok()
                    .flatten();
                if hwnd.is_none() {
                    handle
                        .update(cx, |_, window, _| window.remove_window())
                        .ok();
                }
                Some((handle.into(), view, hwnd?))
            });
            // The style and size calls send the window messages that GPUI answers by borrowing
            // the app, which is borrowed here: they are made from a task, before the first show.
            cx.spawn(async move |cx| {
                if let Some((_, _, hwnd)) = &made {
                    ghost_window::prepare(*hwnd, physical);
                }
                this.update(cx, |strip, cx| strip.ghost_made(made, cx)).ok();
            })
            .detach();
        });
    }

    /// The ghost's window exists: keep it while the drag lasts, else close it.
    fn ghost_made(
        &mut self,
        made: Option<(AnyWindowHandle, Entity<TabGhost>, ghost_window::Handle)>,
        cx: &mut Context<Self>,
    ) {
        self.ghost_pending = false;
        let Some((window, view, hwnd)) = made else {
            return;
        };
        let ghost = Ghost {
            window,
            view,
            hwnd,
            shown: false,
            placed: None,
            moves: 0,
            spent: Duration::ZERO,
            worst: Duration::ZERO,
        };
        if self.drag.is_none() {
            Self::remove_ghost(ghost, cx);
            return;
        }
        self.ghost = Some(ghost);
        // The pointer may be outside already and still: show it without waiting for a move.
        let outside = self.drag.as_ref().is_some_and(|drag| drag.outside);
        if outside && let (Some(ghost), Some(at)) = (self.ghost.as_mut(), self.ghost_at) {
            ghost.view.update(cx, |view, cx| view.show(cx));
            ghost.shown = true;
            ghost.placed = Some(at);
            Self::place_ghost(ghost.hwnd, at, true, cx);
        }
        cx.notify();
    }

    /// Hides the ghost and closes its window.
    fn close_ghost(&mut self, cx: &mut Context<Self>) {
        self.ghost_at = None;
        if let Some(ghost) = self.ghost.take() {
            Self::remove_ghost(ghost, cx);
        }
    }

    fn remove_ghost(ghost: Ghost, cx: &mut Context<Self>) {
        if ghost.moves > 0 {
            tracing::info!(
                moves = ghost.moves,
                mean_us = ghost.spent.as_micros() / u128::from(ghost.moves),
                worst_us = ghost.worst.as_micros(),
                "tab ghost: SetWindowPos per pointer move"
            );
        }
        let (window, hwnd) = (ghost.window, ghost.hwnd);
        cx.spawn(async move |_, cx| {
            ghost_window::hide(hwnd);
            cx.update(|cx| {
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            })
            .ok();
        })
        .detach();
    }

    /// Esc during a drag: the tab goes back to the slot it was lifted from.
    fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        self.press = None;
        self.escape = None;
        let Some(drag) = self.drag.take() else {
            return;
        };
        self.close_ghost(cx);
        if let Some(index) = self.items.iter().position(|item| item.id == drag.id)
            && index != drag.origin
        {
            cx.emit(TabRequest::Move(drag.id, drag.origin));
        }
        // Settle: from where the tab was held into the slot it was lifted from.
        let widths: Vec<f32> = self
            .items
            .iter()
            .map(|item| self.width_of(item.id))
            .collect();
        let content = self.layout.borrow().content;
        if let Some(slot) = lefts(&widths, f32::from(space::S4)).get(drag.origin)
            && !self.reduced
        {
            let held = f32::from(drag.pointer.x - drag.grab.x);
            let slot = slot + f32::from(content.origin.x);
            self.slides
                .insert(drag.id, Ease::new(held - slot, 0.0, false));
        }
        cx.notify();
    }

    fn pointer_released(&mut self, at: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        self.press = None;
        self.escape = None;
        let Some(drag) = self.drag.take() else {
            return;
        };
        self.close_ghost(cx);
        if drag.torn || Self::is_outside(at, window) {
            cx.emit(TabRequest::Drop {
                id: drag.id,
                at,
                grab: drag.grab,
                torn: drag.torn,
            });
        }
        // Settle: from where the tab was held into its slot.
        let slot = self
            .layout
            .borrow()
            .tabs
            .get(&drag.id)
            .map(|bounds| f32::from(bounds.origin.x));
        if let Some(slot) = slot
            && !self.reduced
        {
            let held = f32::from(at.x - drag.grab.x);
            self.slides
                .insert(drag.id, Ease::new(held - slot, 0.0, false));
        }
        cx.notify();
    }

    // ---- drawing -------------------------------------------------------------------------

    /// The icon and the name: a tab's face.
    fn face(title: SharedString, icon: Option<Icon>, active: bool, colors: Colors) -> Div {
        let ink = if active { colors.ink } else { colors.ink2 };
        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(space::S8)
            .child(
                svg()
                    .path(icon.map_or(icon::FOLDER, Icon::path))
                    .size(metrics::ICON_SMALL)
                    .flex_none()
                    .text_color(ink),
            )
            // GPUI's `truncate` clips with no ellipsis (Y2 B1); this shapes again per layout.
            .child(
                crate::components::middle_text::end_line(title)
                    .flex_1()
                    .text_color(ink),
            )
    }

    /// Scrolls to the snap point `to`, tweened from where the strip shows now.
    fn scroll_to(&mut self, to: f32) {
        let from = self.scroll.at(Instant::now());
        self.scroll = Scroll {
            to,
            ease: ((from - to).abs() > 0.5).then(|| Ease::new(from, to, self.reduced)),
        };
    }

    /// The wheel over the tabs or the gaps between them.
    fn wheel_scrolled(
        &mut self,
        event: &ScrollWheelEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.overflow {
            return;
        }
        // A vertical wheel scrolls the strip too; down or right goes towards the end.
        let delta = event.delta.pixel_delta(window.line_height());
        let amount = if delta.x.abs() > delta.y.abs() {
            delta.x
        } else {
            delta.y
        };
        cx.stop_propagation();
        let dir = self.wheel.push(-f32::from(amount));
        if dir != 0 {
            self.step_scroll(dir);
            cx.notify();
        }
    }

    /// The arrows and the wheel: one tab towards `dir` (negative: left).
    fn step_scroll(&mut self, dir: i32) {
        let view = f32::from(self.layout.borrow().viewport.size.width);
        let to = tab_scroll::step(
            self.scroll.to,
            dir,
            self.items.len(),
            f32::from(size::TAB_WIDTH_MIN),
            f32::from(space::S4),
            view,
        );
        self.scroll_to(to);
    }

    /// One scroll arrow, `a` of the way in.
    fn arrow(
        &self,
        dir: i32,
        enabled: bool,
        a: f32,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (path, id) = if dir < 0 {
            (icon::BACK, "tab-arrow-left")
        } else {
            (icon::FORWARD, "tab-arrow-right")
        };
        let button = div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(size::TAB_ARROW)
            .h(size::TAB_NEW)
            .rounded(radius::row())
            .child(
                svg()
                    .path(path)
                    .size(metrics::ICON_SMALL)
                    .text_color(if enabled { colors.ink2 } else { colors.ink3 }),
            );
        let button = if enabled {
            button
                .cursor_pointer()
                .hover(|style| style.bg(colors.hover))
                .active(|style| style.bg(colors.field))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.step_scroll(dir);
                    cx.notify();
                }))
        } else {
            button
        };
        // The slot grows from nothing, so the tabs make room as the arrows fade in. It takes the
        // pointer: the row under it is a window drag layer.
        div()
            .id(("tab-arrow-slot", usize::from(dir > 0)))
            .flex()
            .flex_none()
            .items_center()
            .overflow_hidden()
            .w(px(f32::from(size::TAB_ARROW) * a))
            .h(size::CONTROL)
            .opacity(a)
            .occlude()
            .child(button)
    }

    /// Records where `id` was drawn, for the next frame's reading.
    fn measure(&self, id: TabId) -> impl IntoElement {
        let layout = Rc::clone(&self.layout);
        canvas(
            move |bounds, _, _| {
                layout.borrow_mut().tabs.insert(id, bounds);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// One tab in the row.
    fn tab(
        &self,
        item: &TabItem,
        offset: f32,
        overflow: bool,
        colors: Colors,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = item.id;
        let hover = self.hover.get(&id).copied();
        let hovered = hover == Some(true);
        let animation = motion::timing_for(motion::QUICK, reduced).animation();
        // Hover lightens an inactive tab half way to the active fill; the active one has no hover.
        let hover_fill = crate::theme::colors::mix(colors.tab_inactive, colors.chrome, 0.5);
        let fill = if item.active {
            None
        } else {
            Some(colors.tab_inactive)
        };
        let hover_layer = match hover.filter(|_| !item.active) {
            Some(over) => div()
                .id(("tab-hover", id.0))
                .absolute()
                // Pinned to the tab's own corner: with no inset an absolute child starts inside
                // the padding, which put this layer (and `measure`) 12 px right of the tab.
                .top_0()
                .left_0()
                .size_full()
                .rounded(radius::row())
                .with_animation(
                    (SharedString::from("tab-hover-fade"), usize::from(over)),
                    animation,
                    move |layer, t| layer.bg(hover_fill.opacity(if over { t } else { 1.0 - t })),
                )
                .into_any_element(),
            None => div().into_any_element(),
        };

        let group = SharedString::from(format!("tab-{}", id.0));
        // A narrow tab has no room for a close button at rest: it shows on hover only, over the
        // title's end with the tab's own fill behind it.
        let narrow = overflow || self.width_of(id) < f32::from(size::TAB_NARROW);
        let close_visible = if narrow {
            hovered
        } else {
            item.active || hovered
        };
        let close_fill = if item.active {
            colors.chrome
        } else {
            hover_fill
        };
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
            .left(px(offset))
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S8)
            .map(|tab| {
                if overflow {
                    // Past the least width the tabs stop shrinking and the strip scrolls.
                    tab.flex_none().w(size::TAB_WIDTH_MIN)
                } else {
                    tab.flex_shrink()
                        .w(size::TAB_WIDTH)
                        .min_w(size::TAB_WIDTH_MIN)
                }
            })
            .h(size::CONTROL)
            .pl(space::S12)
            .pr(space::S4)
            .rounded(radius::row())
            .when_some(fill, |tab, fill| tab.bg(fill))
            .overflow_hidden()
            .cursor_pointer()
            // The row under the strip is a window drag layer (the system's caption), so a tab must
            // end the hit test with `occlude`: `block_mouse_except_scroll` leaves the caption in
            // it and a press on a tab moves the window. The wheel is handled here for that reason.
            .occlude()
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                this.wheel_scrolled(event, window, cx);
            }))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                this.hover.insert(id, *over);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.pointer_pressed(id, event.position);
                    cx.emit(TabRequest::Activate(id));
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.menu = Some((id, event.position));
                    cx.notify();
                }),
            )
            // A click quicker than a frame: its release comes before the window-level listeners
            // exist, so the press ends here, or the next move would start a drag with no button.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    if this.drag.is_none() {
                        this.press = None;
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |_, _: &MouseUpEvent, _, cx| {
                    cx.emit(TabRequest::Close(id));
                }),
            )
            .child(hover_layer)
            .child(self.measure(id))
            .child(Self::face(
                item.title.clone(),
                item.icon,
                item.active,
                colors,
            ))
            // Absent, not transparent, while hidden: a button nobody can see takes no click.
            .child(match (close_visible, narrow) {
                (true, true) => div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .flex()
                    .items_center()
                    .pr(space::S4)
                    .pl(space::S4)
                    .bg(close_fill)
                    .child(close)
                    .into_any_element(),
                (true, false) => close.into_any_element(),
                (false, true) => div().into_any_element(),
                (false, false) => div().flex_none().size(size::TAB_CLOSE).into_any_element(),
            })
    }

    /// The slot a dragged tab holds open: nothing to see, but measured like a tab so the plate
    /// can sit in it.
    fn placeholder(&self, id: TabId, width: f32) -> AnyElement {
        div()
            .id(("tab-slot", id.0))
            .relative()
            .flex_none()
            .w(px(width))
            .h(size::CONTROL)
            .child(self.measure(id))
            .into_any_element()
    }

    /// The tab under the pointer, lifted.
    fn lifted(
        &self,
        drag: &Drag,
        title: SharedString,
        icon: Option<Icon>,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let strip = self.layout.borrow().strip;
        let theme = Theme::get(cx);
        let mut left = f32::from(drag.pointer.x - drag.grab.x - strip.origin.x);
        if !drag.torn {
            // Within the viewport while the strip scrolls, else within the strip.
            let (from, room) = if self.overflow {
                let view = self.layout.borrow().viewport;
                (
                    f32::from(view.origin.x - strip.origin.x),
                    f32::from(view.size.width),
                )
            } else {
                (0.0, f32::from(strip.size.width))
            };
            left = left.clamp(from, from + (room - drag.width).max(0.0));
        }
        let top = f32::from(drag.pointer.y - drag.grab.y - strip.origin.y);
        deferred(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(drag.width))
                .h(size::CONTROL)
                .flex()
                .flex_row()
                .items_center()
                .pl(space::S12)
                .pr(space::S4)
                .rounded(radius::row())
                .bg(colors.raised)
                .border_1()
                .border_color(theme.edge())
                .shadow(elevation::popover(theme.appearance, &colors))
                .child(Self::face(title, icon, true, colors)),
        )
        .with_priority(2)
        .into_any_element()
    }

    /// The context menu, with a backdrop that closes it.
    fn context_menu(
        &self,
        id: TabId,
        at: Point<Pixels>,
        window: &Window,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::get(cx);
        let many = self.items.len() > 1;
        let last = self.items.last().is_some_and(|item| item.id == id);
        let rows: [(&'static str, bool, TabRequest); 5] = [
            ("New tab", true, TabRequest::New),
            ("Duplicate tab", true, TabRequest::Duplicate(id)),
            ("Move to new window", many, TabRequest::ToNewWindow(id)),
            ("Close other tabs", many, TabRequest::CloseOthers(id)),
            ("Close tabs to the right", !last, TabRequest::CloseRight(id)),
        ];
        let mut panel = div()
            .id("tab-menu")
            .occlude()
            .min_w(metrics::MENU_MIN_WIDTH)
            .flex()
            .flex_col()
            .p(space::S4)
            .bg(colors.raised)
            .shadow(elevation::popover(theme.appearance, &colors))
            .rounded(theme.shape.radius_large)
            .border_1()
            .border_color(theme.edge())
            .text_size(text::SMALL.size)
            .text_color(colors.ink);
        for (index, (label, enabled, request)) in rows.into_iter().enumerate() {
            let row = div()
                .id(("tab-menu-row", index))
                .flex()
                .items_center()
                .h(metrics::MENU_ITEM_HEIGHT)
                .px(space::S8)
                .rounded(radius::row());
            panel = panel.child(if enabled {
                row.cursor_pointer()
                    .hover(|style| style.bg(colors.hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.menu = None;
                        cx.emit(request);
                        cx.notify();
                    }))
                    .child(label)
            } else {
                row.text_color(colors.ink3).child(label)
            });
        }
        let viewport = window.viewport_size();
        let entrance = motion::timing_for(motion::QUICK, self.reduced).animation();
        let menu =
            panel.with_animation(("tab-menu-in", id.0), entrance, |panel, t| panel.opacity(t));
        deferred(
            anchored()
                .position(point(Pixels::ZERO, Pixels::ZERO))
                .child(
                    div()
                        .id("tab-menu-backdrop")
                        .w(viewport.width)
                        .h(viewport.height)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.menu = None;
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                this.menu = None;
                                cx.notify();
                            }),
                        )
                        .child(anchored().position(at).child(menu)),
                ),
        )
        .with_priority(3)
        .into_any_element()
    }
}

impl Default for TabStrip {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for TabStrip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let reduced = motion::reduced(cx);
        self.reduced = reduced;
        let now = Instant::now();
        let grow = motion::timing_for(motion::STANDARD, reduced).animation();
        let mut busy = false;

        self.closing
            .retain(|gone| now.saturating_duration_since(gone.since) < motion::STANDARD.duration);
        self.slides.retain(|_, ease| ease.running(now));
        busy |= !self.closing.is_empty() || !self.slides.is_empty();

        // Overflow: the tabs do not fit at their least width. The arrows' share is added back to
        // the viewport, or the arrows appearing would shrink it and flip the mode again.
        let (n, min, gap) = (
            self.items.len(),
            f32::from(size::TAB_WIDTH_MIN),
            f32::from(space::S4),
        );
        let view = f32::from(self.layout.borrow().viewport.size.width);
        let arrow_w = f32::from(size::TAB_ARROW);
        let arrows_in = self.arrows.at(now);
        // Unmeasured (the first frame) is not overflow.
        let overflow =
            view > 0.0 && tab_scroll::overflows(n, min, gap, view + 2.0 * arrow_w * arrows_in);
        if overflow != self.overflow {
            self.overflow = overflow;
            self.arrows = Ease::new(arrows_in, if overflow { 1.0 } else { 0.0 }, reduced);
            if !overflow {
                self.scroll = Scroll::default();
            }
            // The tabs change width this frame; measure them again next.
            busy = true;
        }
        let arrows_busy = self.arrows.running(now);
        busy |= arrows_busy;
        if overflow && !arrows_busy {
            // The viewport, the count or the active tab changed: rest on a snap point again.
            let to = tab_scroll::snap(self.scroll.to, n, min, gap, view);
            let to = match self.items.iter().position(|item| item.active) {
                Some(index) if self.reveal => tab_scroll::reveal(to, index, n, min, gap, view),
                _ => to,
            };
            self.reveal = false;
            if (to - self.scroll.to).abs() > 0.5 {
                self.scroll_to(to);
            }
        } else if !overflow && !arrows_busy {
            self.reveal = false;
        }
        // A tab dragged to an edge scrolls the strip a tab at a time, also with the pointer
        // still.
        let edge = self
            .drag
            .as_ref()
            .filter(|drag| !drag.torn)
            .and_then(|drag| {
                let viewport = self.layout.borrow().viewport;
                let (left, right) = (
                    f32::from(viewport.origin.x),
                    f32::from(viewport.origin.x + viewport.size.width),
                );
                let x = f32::from(drag.pointer.x);
                if x < left + EDGE_ZONE {
                    Some(-1)
                } else if x > right - EDGE_ZONE {
                    Some(1)
                } else {
                    None
                }
            });
        match edge.filter(|_| overflow && !arrows_busy) {
            Some(dir) => {
                busy = true;
                if self
                    .edge_at
                    .is_none_or(|at| now.saturating_duration_since(at) >= EDGE_PERIOD)
                {
                    self.edge_at = Some(now);
                    self.step_scroll(dir);
                }
            }
            None => self.edge_at = None,
        }
        let scrolled = if overflow { self.scroll.at(now) } else { 0.0 };
        busy |= overflow && self.scroll.ease.is_some_and(|ease| ease.running(now));

        if self.drag.is_none() && self.ghost.is_some() {
            self.close_ghost(cx);
        }
        let dragged = self.drag.as_ref().map(|drag| drag.id);
        let ghost_shown = self.ghost.as_ref().is_some_and(|ghost| ghost.shown);
        let mut children: Vec<AnyElement> = Vec::new();
        let mut lifted = None;
        for item in &self.items {
            if Some(item.id) == dragged
                && let Some(drag) = &self.drag
            {
                busy |= drag.open.running(now);
                children.push(self.placeholder(item.id, drag.width * drag.open.at(now)));
                // The window under the pointer stands for the tab while it is outside.
                if !(drag.outside && ghost_shown) {
                    lifted = Some(self.lifted(drag, item.title.clone(), item.icon, colors, cx));
                }
                continue;
            }
            let offset = self.slides.get(&item.id).map_or(0.0, |ease| ease.at(now));
            let tab = self.tab(item, offset, overflow, colors, reduced, cx);
            // A new tab grows in from nothing. The key is the tab's own, so the element ids under
            // it stay the same for its life.
            let growing = self.fresh.get(&item.id).is_some_and(|since| {
                since.elapsed() <= motion::STANDARD.duration.saturating_mul(2)
            });
            let to_width = if overflow {
                min
            } else {
                f32::from(size::TAB_WIDTH)
            };
            children.push(if growing {
                div()
                    .flex()
                    .flex_row()
                    .flex_shrink()
                    .overflow_hidden()
                    .child(tab)
                    .with_animation(("tab-grow", item.id.0), grow.clone(), move |frame, t| {
                        frame.w(px(motion::lerp(0.0, to_width, t))).opacity(t)
                    })
                    .into_any_element()
            } else {
                tab.into_any_element()
            });
        }
        // Closing tabs shrink in the slot they left.
        for (n, gone) in self.closing.iter().enumerate() {
            let t = (now.saturating_duration_since(gone.since).as_secs_f32()
                / motion::STANDARD.duration.as_secs_f32())
            .clamp(0.0, 1.0);
            let ghost = div()
                .flex()
                .flex_none()
                .overflow_hidden()
                .w(px(motion::lerp(gone.width, 0.0, t)))
                .h(size::CONTROL)
                .opacity(1.0 - t)
                .pl(space::S12)
                .items_center()
                .bg(colors.tab_inactive)
                .rounded(radius::row())
                .child(Self::face(gone.title.clone(), gone.icon, false, colors))
                .into_any_element();
            children.insert((gone.at + n).min(children.len()), ghost);
        }

        // The plate: under the active tab (or the slot of the dragged one), sliding from where it
        // was after a switch.
        let content = self.layout.borrow().content;
        let target = self
            .items
            .iter()
            .find(|item| item.active)
            .and_then(|item| self.layout.borrow().tabs.get(&item.id).copied())
            .map(|bounds| Span {
                left: f32::from(bounds.origin.x - content.origin.x),
                width: f32::from(bounds.size.width),
            });
        let shown = target.map(|target| match self.plate {
            Some(plate) => match plate.tween.at(now) {
                Some(t) => {
                    busy = true;
                    Span {
                        left: motion::lerp(plate.from.left, target.left, t),
                        width: motion::lerp(plate.from.width, target.width, t),
                    }
                }
                None => target,
            },
            None => target,
        });
        if shown.is_none() && !self.items.is_empty() {
            // The first frame has no measurements yet.
            busy = true;
        }
        self.shown = shown;
        let plate = shown.map(|span| {
            div()
                .absolute()
                .top_0()
                .left(px(span.left))
                .w(px(span.width))
                // Down to the row's bottom edge, so the active tab joins the toolbar below it.
                .h(px(strip_height()))
                .rounded_t(radius::row())
                .bg(colors.chrome)
        });

        // The strip's own measure, and the pointer listeners while a button is down on a tab.
        let listening = self.press.is_some() || self.drag.is_some();
        let layout = Rc::clone(&self.layout);
        let this = cx.entity();
        let strip_canvas = canvas(
            move |bounds, _, _| {
                layout.borrow_mut().strip = bounds;
            },
            move |_, (), window, _| {
                if !listening {
                    return;
                }
                let moved = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase.capture() {
                        moved.update(cx, |strip, cx| {
                            strip.pointer_moved(event.position, window, cx)
                        });
                    }
                });

                let released = this.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase.capture() && event.button == MouseButton::Left {
                        released.update(cx, |strip, cx| {
                            strip.pointer_released(event.position, window, cx);
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();
        if busy || self.was_busy {
            window.request_animation_frame();
        }
        self.was_busy = busy;

        let menu = self
            .menu
            .map(|(id, at)| self.context_menu(id, at, window, colors, cx));

        // The tabs sit in a row that the viewport clips; the scroll moves the row.
        let content_layout = Rc::clone(&self.layout);
        let content_canvas = canvas(
            move |bounds, _, _| {
                content_layout.borrow_mut().content = bounds;
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let row = div()
            .id("tab-row-inner")
            .relative()
            .flex()
            .flex_row()
            .items_start()
            .gap(space::S4)
            .left(px(-scrolled))
            .map(|row| {
                if overflow {
                    row.flex_none()
                        .w(px(tab_scroll::content_width(n, min, gap)))
                } else {
                    row.flex_shrink().min_w_0()
                }
            })
            .child(content_canvas)
            .children(plate)
            .children(children);
        let viewport_layout = Rc::clone(&self.layout);
        let viewport_canvas = canvas(
            move |bounds, _, _| {
                viewport_layout.borrow_mut().viewport = bounds;
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let viewport = div()
            .id("tab-viewport")
            .relative()
            .flex()
            .flex_row()
            .flex_shrink()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                this.wheel_scrolled(event, window, cx);
            }))
            .child(viewport_canvas)
            .child(row);

        let max = tab_scroll::max_offset(n, min, gap, view);
        let arrows = (arrows_in > 0.001 || overflow).then(|| {
            (
                self.arrow(-1, self.scroll.to > 0.5, arrows_in, colors, cx),
                self.arrow(1, self.scroll.to < max - 0.5, arrows_in, colors, cx),
            )
        });
        let (left_arrow, right_arrow) = arrows.unzip();

        div()
            .id("tab-strip")
            .relative()
            .flex()
            .flex_row()
            .flex_shrink()
            .min_w_0()
            .h(px(strip_height()))
            // The row centres this: its top margin makes the strip end at the row's bottom edge.
            .mt(size::TAB_BAR - px(strip_height()))
            .items_start()
            .child(strip_canvas)
            .children(left_arrow)
            .child(viewport)
            .children(right_arrow)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(size::CONTROL)
                    .ml(space::S4)
                    .child(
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
                            .on_click(
                                cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(TabRequest::New)),
                            )
                            .child(
                                svg()
                                    .path(icon::PLUS)
                                    .size(metrics::ICON_SMALL)
                                    .text_color(colors.ink2),
                            ),
                    ),
            )
            .children(lifted)
            .children(menu)
    }
}
