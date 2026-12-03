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

//! A tab dragged between windows (Y4 U2, app §3 and §4).
//!
//! The window the drag began in keeps the mouse capture, so it runs the whole drag. The dragged
//! tab is in one of three places:
//!
//! - **home**, in this window's strip, as an ordinary reorder;
//! - **floating**, a real window of its own under the pointer, made hidden as soon as the tab is
//!   pulled from the strip and grown out of it past the tear-off distance;
//! - **docked** in another window's strip, which holds a placeholder open for it while the
//!   floating window shrinks into it.
//!
//! A window's only tab has no home to leave: the window itself is the floating one.
//!
//! The tab changes hands only on release; Esc leaves every window as it was. Off Windows none of
//! this runs ([`tab_window::supported`] is false) and a tab becomes a window, or joins another,
//! on release.

use std::time::{Duration, Instant};

use gpui::{AsyncApp, Context, Pixels, Point, Task, WeakEntity, Window, WindowHandle, point, px};

use super::Workspace;
use crate::components::tab_strip::{DragReport, TabItem};
use crate::platform::tab_window::{self, Handle, Stage, Thumbnail};
use crate::state::tab_drag::{Rect, between, docks, float_origin, held_rect};
use crate::state::tabs::TabId;
use crate::theme::motion::{self, Tween};
use crate::theme::scale::size;

/// How often a morph redraws its picture.
const MORPH_TICK: Duration = Duration::from_millis(8);
/// How long a window gets to put a frame on screen before the picture over it goes.
const SWAP: Duration = Duration::from_millis(32);
/// How long a new floating window may take to draw before it is used as it is.
const FIRST_FRAMES: Duration = Duration::from_millis(500);
/// How long the system's own activation is given before the window is put back (it re-applies
/// the place a hidden window was made with).
const ACTIVATE: Duration = Duration::from_millis(30);
/// How often a drag checks that the button is still held, and how many misses end it.
const WATCH: Duration = Duration::from_millis(100);
const WATCH_MISSES: u32 = 3;
/// How faint a window is while it is still the size of a tab.
const FAINT: f32 = 0.35;

/// Where the dragged tab is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    Home,
    Floating,
    Docked(WindowHandle<Workspace>),
}

/// The window that follows the pointer.
#[derive(Debug, Clone, Copy)]
struct Float {
    window: WindowHandle<Workspace>,
    handle: Handle,
}

enum Floating {
    None,
    Making,
    Ready(Float),
}

/// How the tab is held, which places the floating window and the pictures of a morph.
#[derive(Debug, Clone, Copy)]
struct Shape {
    /// Where a window's first tab sits (logical).
    home: (f32, f32),
    /// Where on the tab it is held (logical).
    grab: (f32, f32),
    /// The tab's width (logical).
    width: f32,
}

impl Shape {
    fn of(report: &DragReport) -> Self {
        Self {
            home: (f32::from(report.home.x), f32::from(report.home.y)),
            grab: (f32::from(report.grab.x), f32::from(report.grab.y)),
            width: report.width,
        }
    }

    /// The window rectangle that keeps the tab of `handle`'s window under `cursor`.
    fn window_at(&self, handle: Handle, cursor: (i32, i32)) -> Option<Rect> {
        let frame = tab_window::frame(handle)?;
        let inset = (
            frame.client.0.saturating_sub(frame.window.0),
            frame.client.1.saturating_sub(frame.window.1),
        );
        let (x, y) = float_origin(cursor, inset, self.home, self.grab, frame.scale);
        Some((x, y, frame.window.2, frame.window.3))
    }

    /// The picture of that window's content with the window there, and of the tab held.
    fn pictures(&self, handle: Handle, cursor: (i32, i32)) -> Option<(Rect, Rect)> {
        let frame = tab_window::frame(handle)?;
        let window = self.window_at(handle, cursor)?;
        let content = (
            window.0.saturating_add(frame.client.0 - frame.window.0),
            window.1.saturating_add(frame.client.1 - frame.window.1),
            frame.size.0,
            frame.size.1,
        );
        let tab = held_rect(
            cursor,
            self.grab,
            (self.width, f32::from(size::CONTROL)),
            frame.scale,
        );
        Some((content, tab))
    }
}

/// One tab drag under way.
pub(super) struct Carry {
    id: TabId,
    tab: TabItem,
    shape: Shape,
    /// This window.
    home: Handle,
    /// The window's only tab: the window itself floats. Its frame when the drag began.
    whole: Option<tab_window::Frame>,
    floating: Floating,
    place: Place,
    /// A move of the floating window is waiting to run.
    moving: bool,
    /// The grow or shrink under way; dropping it removes its picture.
    morph: Option<Task<()>>,
    /// Ends the drag if its release never arrives.
    _watch: Task<()>,
    /// A trace of the moves (rule 5): how many, their time together and the longest.
    moves: (u32, Duration, Duration),
}

impl Carry {
    /// The native window that follows the pointer, once there is one.
    fn follower(&self) -> Option<Handle> {
        if self.whole.is_some() {
            return Some(self.home);
        }
        match self.floating {
            Floating::Ready(float) => Some(float.handle),
            _ => None,
        }
    }
}

/// Grows `subject`'s window out of the held tab (`grow`) or shrinks it into it, as a live
/// picture over the window while the window itself is cloaked. Both ends follow the pointer.
async fn morph(subject: Handle, shape: Shape, grow: bool, reduced: bool, cx: &mut AsyncApp) {
    if reduced {
        place_at_pointer(subject, shape);
        tab_window::cloak(subject, !grow);
        return;
    }
    let stage = Stage::new();
    let thumbnail = stage
        .as_ref()
        .and_then(|stage| Thumbnail::new(stage.handle(), subject));
    let (Some(stage), Some(thumbnail)) = (stage, thumbnail) else {
        // No picture to be had: the change is simply made.
        place_at_pointer(subject, shape);
        tab_window::cloak(subject, !grow);
        return;
    };
    let tween = Tween::new(Instant::now(), motion::timing_for(motion::QUICK, false));
    let mut hidden = grow;
    loop {
        let step = tween.at(Instant::now());
        let t = step.unwrap_or(1.0);
        // How much of a window it is: 0 a tab, 1 whole.
        let whole = if grow { t } else { 1.0 - t };
        if let Some((content, tab)) =
            tab_window::cursor().and_then(|cursor| shape.pictures(subject, cursor))
        {
            let rect = between(tab, content, whole);
            let opacity = if grow {
                motion::lerp(FAINT, 1.0, t)
            } else {
                1.0 - t
            };
            stage.show(rect);
            thumbnail.place(
                (0, 0, rect.2, rect.3),
                (opacity.clamp(0.0, 1.0) * 255.0) as u8,
            );
        }
        if !hidden {
            // The picture is up: the window under it can go.
            tab_window::cloak(subject, true);
            hidden = true;
        }
        if step.is_none() {
            break;
        }
        cx.background_executor().timer(MORPH_TICK).await;
    }
    if grow {
        place_at_pointer(subject, shape);
        tab_window::cloak(subject, false);
        cx.background_executor().timer(SWAP).await;
    }
}

fn place_at_pointer(handle: Handle, shape: Shape) {
    if let Some(rect) = tab_window::cursor().and_then(|cursor| shape.window_at(handle, cursor)) {
        tab_window::move_to(handle, rect.0, rect.1);
    }
}

/// Closes a window that never became the user's.
fn discard(window: WindowHandle<Workspace>, cx: &mut gpui::App) {
    window
        .update(cx, |_, window, cx| {
            crate::views::aux_window::close_window(window, cx);
        })
        .ok();
}

/// The other main windows, with their native handles.
fn others(me: Handle, cx: &mut gpui::App) -> Vec<(WindowHandle<Workspace>, Handle)> {
    crate::views::aux_window::main_windows(cx)
        .into_iter()
        .filter_map(|window| window.downcast::<Workspace>())
        .filter_map(|window| {
            // The window being updated (this one) refuses, and is not wanted anyway.
            let handle = window
                .update(cx, |_, window, _| tab_window::handle_of(window))
                .ok()
                .flatten()?;
            (handle != me).then_some((window, handle))
        })
        .collect()
}

fn local_point(frame: &tab_window::Frame, cursor: (i32, i32)) -> Point<Pixels> {
    let (x, y) = frame.local(cursor);
    point(px(x), px(y))
}

impl Workspace {
    /// The pointer moved with a tab held.
    pub(super) fn carry_moved(
        &mut self,
        report: DragReport,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !tab_window::supported() || window.is_fullscreen() {
            return;
        }
        if self.carry.is_none() {
            self.carry = self.carry_begin(&report, window, cx);
        }
        let Some(carry) = self.carry.as_mut() else {
            return;
        };
        if carry.id != report.id {
            return;
        }
        carry.shape = Shape::of(&report);
        if report.pull && carry.whole.is_none() && matches!(carry.floating, Floating::None) {
            self.make_floating(window, cx);
        }
        self.carry_follow(cx);
    }

    fn carry_begin(
        &mut self,
        report: &DragReport,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Carry> {
        let home = tab_window::handle_of(window)?;
        let tab = self.tab_strip.read(cx).item(report.id)?;
        let whole = if self.tabs.len() < 2 {
            Some(tab_window::frame(home)?)
        } else {
            None
        };
        if let Some(frame) = whole {
            self.tab_strip.update(cx, |strip, cx| strip.set_still(cx));
            if frame.maximized {
                cx.spawn(async move |_, _| tab_window::unmaximize(home))
                    .detach();
            }
        }
        let me = window.window_handle();
        let watch = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let mut misses = 0;
            while misses < WATCH_MISSES {
                cx.background_executor().timer(WATCH).await;
                misses = if tab_window::button_down() {
                    0
                } else {
                    misses + 1
                };
            }
            // The release was lost: end the drag where it is.
            me.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.tab_strip
                        .update(cx, |strip, cx| strip.release_lost(window, cx));
                })
                .ok();
            })
            .ok();
        });
        Some(Carry {
            id: report.id,
            tab,
            shape: Shape::of(report),
            home,
            whole,
            floating: Floating::None,
            place: if whole.is_some() {
                Place::Floating
            } else {
                Place::Home
            },
            moving: false,
            morph: None,
            _watch: watch,
            moves: (0, Duration::ZERO, Duration::ZERO),
        })
    }

    /// Makes the floating window, hidden, and says when it has drawn.
    fn make_floating(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.carry.as_ref().map(|carry| carry.id) else {
            return;
        };
        // The tab as it is now; this window keeps it until the release.
        if self.tabs.active_id() == id {
            self.save_active_tab(cx);
        }
        let Some(snapshot) = self.tabs.get(id).map(|tab| tab.snapshot().clone()) else {
            return;
        };
        let Some(carry) = self.carry.as_mut() else {
            return;
        };
        carry.floating = Floating::Making;
        let (home, shape) = (carry.home, carry.shape);
        let me = window.window_handle();
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let asked = Instant::now();
            let made = crate::open_floating_tab_window(cx, snapshot);
            let handle = made.and_then(|made| {
                made.update(cx, |_, window, _| tab_window::handle_of(window))
                    .ok()
                    .flatten()
            });
            let (Some(made), Some(handle)) = (made, handle) else {
                if let Some(made) = made {
                    discard(made, cx);
                }
                return;
            };
            cx.spawn(async move |cx| {
                // Cloaked before it is first shown; the size is this window's.
                tab_window::cloak(handle, true);
                if let Some(frame) = tab_window::frame(home) {
                    let wide = if frame.maximized {
                        tab_window::restored_size(home)
                    } else {
                        Some((frame.window.2, frame.window.3))
                    };
                    let at = tab_window::cursor().unwrap_or(frame.client);
                    if let Some((w, h)) = wide {
                        tab_window::float(handle, (at.0, at.1, w, h));
                        place_at_pointer(handle, shape);
                    }
                }
                let (drawn, wait) = async_channel::bounded::<()>(1);
                let late = drawn.clone();
                made.update(cx, |_, window, _| {
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |_, _| {
                            drawn.try_send(()).ok();
                        });
                        window.refresh();
                    });
                    window.refresh();
                })
                .ok();
                // A window that never draws must not hold the drag: the timer says "drawn" too.
                let timer = cx.background_executor().timer(FIRST_FRAMES);
                cx.background_executor()
                    .spawn(async move {
                        timer.await;
                        late.try_send(()).ok();
                    })
                    .detach();
                wait.recv().await.ok();
                tracing::info!(
                    ms = asked.elapsed().as_millis() as u64,
                    "tab drag: floating window drawn"
                );
                let wanted = me
                    .update(cx, |_, _, cx| {
                        this.update(cx, |this, cx| {
                            this.floating_ready(
                                id,
                                Float {
                                    window: made,
                                    handle,
                                },
                                cx,
                            )
                        })
                        .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !wanted {
                    cx.update(|cx| discard(made, cx)).ok();
                }
            })
            .detach();
        });
    }

    /// The floating window has drawn; `false` when its drag is over.
    fn floating_ready(&mut self, id: TabId, float: Float, cx: &mut Context<Self>) -> bool {
        let Some(carry) = self
            .carry
            .as_mut()
            .filter(|carry| carry.id == id && matches!(carry.floating, Floating::Making))
        else {
            return false;
        };
        carry.floating = Floating::Ready(float);
        self.carry_follow(cx);
        true
    }

    /// Puts the tab where the pointer says it belongs and moves whatever follows the pointer.
    fn carry_follow(&mut self, cx: &mut Context<Self>) {
        let Some(carry) = self.carry.as_ref() else {
            return;
        };
        let Some(cursor) = tab_window::cursor() else {
            return;
        };
        let (home, follower, now, whole) = (
            carry.home,
            carry.follower(),
            carry.place,
            carry.whole.is_some(),
        );
        let skip: Vec<Handle> = follower.into_iter().collect();
        let top = tab_window::top_window_at(cursor, &skip);
        let bar = f32::from(size::TAB_BAR);
        let on = |handle: Handle, docked: bool| {
            tab_window::frame(handle).filter(|frame| {
                let (x, y) = frame.local(cursor);
                docks(x, y, frame.size.0 as f32 / frame.scale, bar, docked)
            })
        };
        let there = others(home, cx)
            .into_iter()
            .filter(|(_, handle)| Some(*handle) == top && Some(*handle) != follower)
            .find_map(|(window, handle)| {
                on(handle, now == Place::Docked(window)).map(|frame| (window, frame))
            });
        let next = match there {
            Some((window, _)) => Place::Docked(window),
            None if whole => Place::Floating,
            None if top == Some(home) && on(home, now == Place::Home).is_some() => Place::Home,
            // Until the floating window has drawn the tab stays lifted in this window.
            None if follower.is_none() => Place::Home,
            None => Place::Floating,
        };
        if next != now {
            self.carry_move_to(next, cx);
        }
        match (next, there) {
            (Place::Docked(window), Some((_, frame))) => {
                let Some(carry) = self.carry.as_ref() else {
                    return;
                };
                let (tab, shape) = (carry.tab.clone(), carry.shape);
                let at = local_point(&frame, cursor);
                let grab = point(px(shape.grab.0), px(shape.grab.1));
                window
                    .update(cx, |workspace, _, cx| {
                        workspace.tab_strip.update(cx, |strip, cx| {
                            strip.visit(&tab, shape.width, at, grab, cx);
                        });
                    })
                    .ok();
            }
            (Place::Floating, _) => self.carry_nudge(cx),
            _ => {}
        }
    }

    /// The tab changes places: what stood for it goes and what stands for it now comes.
    fn carry_move_to(&mut self, next: Place, cx: &mut Context<Self>) {
        let reduced = motion::reduced(cx);
        let Some(carry) = self.carry.as_mut() else {
            return;
        };
        let (was, id, shape, follower, whole) = (
            carry.place,
            carry.id,
            carry.shape,
            carry.follower(),
            carry.whole.is_some(),
        );
        carry.place = next;
        if let Place::Docked(window) = was {
            window
                .update(cx, |workspace, _, cx| {
                    workspace
                        .tab_strip
                        .update(cx, |strip, cx| strip.visit_leave(cx));
                })
                .ok();
        }
        // The window under the pointer comes out of the tab, or goes into it.
        if let Some(follower) = follower
            && (was == Place::Floating || next == Place::Floating)
        {
            let grow = next == Place::Floating;
            let task = cx.spawn(async move |_, cx| morph(follower, shape, grow, reduced, cx).await);
            if let Some(carry) = self.carry.as_mut() {
                carry.morph = Some(task);
            }
        }
        if whole {
            return;
        }
        // This window shows another tab while the dragged one is away, as a browser does.
        if was == Place::Home {
            self.show_neighbour(id, cx);
        } else if next == Place::Home {
            self.activate_tab(id, cx);
        }
        self.tab_strip
            .update(cx, |strip, cx| strip.set_stand_in(next != Place::Home, cx));
    }

    /// Moves the floating window after the pointer, from a task (see `platform::tab_window`).
    fn carry_nudge(&mut self, cx: &mut Context<Self>) {
        let Some(carry) = self.carry.as_mut() else {
            return;
        };
        if carry.moving || carry.follower().is_none() {
            return;
        }
        carry.moving = true;
        cx.spawn(async move |this, cx| {
            let target = this
                .update(cx, |this, _| {
                    let carry = this.carry.as_mut()?;
                    carry.moving = false;
                    (carry.place == Place::Floating)
                        .then(|| carry.follower().map(|handle| (handle, carry.shape)))
                        .flatten()
                })
                .ok()
                .flatten();
            let Some((handle, shape)) = target else {
                return;
            };
            let started = Instant::now();
            place_at_pointer(handle, shape);
            let took = started.elapsed();
            this.update(cx, |this, _| {
                if let Some(carry) = this.carry.as_mut() {
                    let (count, spent, worst) = carry.moves;
                    carry.moves = (count + 1, spent + took, worst.max(took));
                }
            })
            .ok();
        })
        .detach();
    }

    /// The button was released: the tab stays where it is. `false` when this drag was not one of
    /// these, or never left the strip's own care.
    pub(super) fn carry_dropped(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(carry) = self.carry.take() else {
            return false;
        };
        carry_trace(&carry);
        if carry.id != id {
            return false;
        }
        match carry.place {
            Place::Home => {
                if let Floating::Ready(float) = carry.floating {
                    cx.defer(move |cx| discard(float.window, cx));
                }
                // A release before the floating window drew still tears the tab off, on release.
                false
            }
            Place::Floating => {
                drop(carry.morph);
                if carry.whole.is_some() {
                    let (handle, shape) = (carry.home, carry.shape);
                    cx.spawn(async move |_, _| {
                        place_at_pointer(handle, shape);
                        tab_window::cloak(handle, false);
                    })
                    .detach();
                } else if let Floating::Ready(float) = carry.floating {
                    self.take_tab(id, cx);
                    keep(float, carry.shape, cx);
                }
                true
            }
            Place::Docked(target) => {
                let slot = target
                    .update(cx, |workspace, _, cx| {
                        workspace
                            .tab_strip
                            .update(cx, |strip, cx| strip.visit_drop(cx))
                    })
                    .ok()
                    .flatten();
                if carry.whole.is_some() {
                    self.save_active_tab(cx);
                }
                let snapshot = self.tabs.get(id).map(|tab| tab.snapshot().clone());
                let (Some(slot), Some(snapshot)) = (slot, snapshot) else {
                    self.put_back(carry, cx);
                    return true;
                };
                let adopted = target
                    .update(cx, |workspace, window, cx| {
                        workspace.adopt_tab(snapshot, slot, cx);
                        window.activate_window();
                    })
                    .is_ok();
                if !adopted {
                    self.put_back(carry, cx);
                    return true;
                }
                if let Floating::Ready(float) = carry.floating {
                    cx.defer(move |cx| discard(float.window, cx));
                }
                if carry.whole.is_some() {
                    // The window it came from has nothing left to show.
                    self.close_tab(id, window, cx);
                } else {
                    self.take_tab(id, cx);
                }
                true
            }
        }
    }

    /// Esc, or the tab went away: every window as it was.
    pub(super) fn carry_cancelled(&mut self, cx: &mut Context<Self>) {
        let Some(carry) = self.carry.take() else {
            return;
        };
        carry_trace(&carry);
        self.put_back(carry, cx);
    }

    fn put_back(&mut self, carry: Carry, cx: &mut Context<Self>) {
        drop(carry.morph);
        if let Place::Docked(window) = carry.place {
            window
                .update(cx, |workspace, _, cx| {
                    workspace
                        .tab_strip
                        .update(cx, |strip, cx| strip.visit_leave(cx));
                })
                .ok();
        }
        if let Floating::Ready(float) = carry.floating {
            cx.defer(move |cx| discard(float.window, cx));
        }
        match carry.whole {
            Some(frame) => {
                let handle = carry.home;
                cx.spawn(async move |_, _| {
                    tab_window::move_to(handle, frame.window.0, frame.window.1);
                    if frame.maximized {
                        tab_window::maximize(handle);
                    }
                    tab_window::cloak(handle, false);
                })
                .detach();
            }
            None if carry.place != Place::Home => self.activate_tab(carry.id, cx),
            None => {}
        }
    }
}

/// The floating window becomes an ordinary one, where it is, and takes the keyboard.
fn keep(float: Float, shape: Shape, cx: &mut Context<Workspace>) {
    cx.spawn(async move |_, cx| {
        let rect = tab_window::cursor().and_then(|cursor| shape.window_at(float.handle, cursor));
        tab_window::cloak(float.handle, true);
        cx.update(|cx| {
            crate::views::aux_window::register_main(cx, float.window.into());
            float
                .window
                .update(cx, |_, window, _| window.activate_window())
                .ok();
        })
        .ok();
        cx.background_executor().timer(ACTIVATE).await;
        if let Some(rect) = rect {
            tab_window::float(float.handle, rect);
        }
        tab_window::settle(float.handle, false);
        cx.background_executor().timer(SWAP).await;
        tab_window::cloak(float.handle, false);
    })
    .detach();
}

fn carry_trace(carry: &Carry) {
    let (count, spent, worst) = carry.moves;
    if count > 0 {
        tracing::info!(
            moves = count,
            mean_us = spent.as_micros() as u64 / u64::from(count),
            worst_us = worst.as_micros() as u64,
            "tab drag: SetWindowPos per pointer move"
        );
    }
}
