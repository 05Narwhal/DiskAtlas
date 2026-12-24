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

//! The top of the window, two rows (y1 item 14). The upper row is the tab strip, an empty drag
//! area and the window's caption buttons; the lower one is back and forward, the path and the
//! search field.
//!
//! The window has no system title bar, so the upper row is also what the user drags the window
//! by.

use gpui::{
    AnimationExt, AnyElement, App, ClickEvent, ClipboardItem, Context, Div, Entity, FocusHandle,
    Hsla, IntoElement, Pixels, Point, Render, SharedString, Stateful, Subscription, Window,
    WindowControlArea, div, prelude::*, svg,
};

use crate::assets::icon;
use crate::components::breadcrumb::Breadcrumb;
use crate::components::menu::{CloseReason, MenuSlot};
use crate::components::path_field::{Closed, PathField};
use crate::components::search_field::SearchField;
use crate::components::tab_strip::TabStrip;
use crate::keymap::context;
use crate::state::menus::{BUILT, MenuState, MenuTarget, build};
use crate::state::navigation::Navigation;
use crate::state::order::SortSpec;
use crate::state::properties::{PropertiesTarget, PropertiesWindows, Request};
use crate::state::settings::Settings;
use crate::state::sources::Sources;
use crate::state::view::ViewState;
use crate::theme::{
    Colors, Theme, metrics, motion,
    scale::{radius, size, space},
};

/// The top bar: navigation buttons, the path, the search field and window controls.
pub struct TitleBar {
    navigation: Entity<Navigation>,
    sources: Entity<Sources>,
    search_field: Entity<SearchField>,
    /// The window's tabs, in the upper row.
    tab_strip: Entity<TabStrip>,
    /// The editable path that replaces the crumbs.
    path_field: Entity<PathField>,
    /// Holds the focus while a breadcrumb menu is open, so a chosen item reaches this view.
    focus: FocusHandle,
    /// The breadcrumb's context menu, while one is open.
    menu: MenuSlot,
    /// The depth of the segment the open menu is about.
    depth: usize,
    /// Where the focus was before the menu took it here.
    previous: Option<FocusHandle>,
    /// Per window control, whether the pointer is over it; `None` until it first was, so a
    /// button at rest does not play a fade-out at start.
    hover: [Option<bool>; Control::COUNT],
    _subscription: Subscription,
}

/// The window controls that fade under the pointer.
#[derive(Clone, Copy)]
enum Control {
    Settings,
    Minimize,
    Maximize,
    Close,
}

impl Control {
    const COUNT: usize = 4;
}

impl TitleBar {
    /// Builds the top bar over `navigation`, with `search_field` at its right.
    pub fn new(
        navigation: Entity<Navigation>,
        sources: Entity<Sources>,
        search_field: Entity<SearchField>,
        tab_strip: Entity<TabStrip>,
        view: Entity<ViewState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<Settings>(|_, cx| cx.notify()).detach();
        let path_field = cx.new(|cx| PathField::new(navigation.clone(), sources.clone(), cx));
        cx.observe(&path_field, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&path_field, |_, _, _: &Closed, cx| cx.notify())
            .detach();
        let subscription = cx.observe_in(&navigation, window, |this, _, window, cx| {
            // A menu belongs to the path it was opened on.
            this.menu.dismiss(window, cx);
            cx.notify();
        });
        Self {
            navigation,
            sources,
            search_field,
            tab_strip,
            path_field,
            focus: cx.focus_handle(),
            menu: MenuSlot::default(),
            depth: 0,
            previous: None,
            hover: [None; Control::COUNT],
            _subscription: subscription,
        }
    }

    /// Ctrl+L, Alt+D, a click beside the crumbs: the path becomes a field.
    pub fn edit_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.path_field
            .update(cx, |field, cx| field.begin(window, cx));
    }

    /// Opens the menu of the breadcrumb segment at `depth`.
    fn open_crumb_menu(
        &mut self,
        depth: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The menus act on host or volume folders; inside an archive there is none to offer.
        if self
            .navigation
            .read(cx)
            .current()
            .is_some_and(|location| location.outer().is_some())
        {
            return;
        }
        let last = self
            .navigation
            .read(cx)
            .current()
            .map(|location| location.crumbs().len().saturating_sub(1));
        let target = MenuTarget::Crumb {
            current: last == Some(depth),
        };
        let state = MenuState {
            built: BUILT,
            can_paste: false,
            sort: SortSpec::default(),
            can_paste_files: false,
            show_hidden: false,
            show_system: false,
            show_sidebar_hidden: false,
            mode: None,
            show_system_volumes: false,
            columns_unavailable: false,
        };
        let items = build(&target, &state);
        if items.is_empty() {
            return;
        }
        self.depth = depth;
        if !self.focus.is_focused(window) {
            self.previous = window.focused(cx);
        }
        window.focus(&self.focus);
        let focus = self.focus.clone();
        self.menu.show(
            items,
            at,
            Some(focus),
            window,
            cx,
            |this, reason, window, cx| {
                this.menu.clear();
                let moved = matches!(
                    reason,
                    CloseReason::FocusLost
                        | CloseReason::Blur
                        | CloseReason::TabNext
                        | CloseReason::TabPrev
                );
                if let Some(previous) = this.previous.take()
                    && !moved
                {
                    window.focus(&previous);
                }
                cx.notify();
            },
        );
    }

    /// The host folder of every segment, when the folder shown is on the host.
    fn crumb_host_paths(&self, cx: &App) -> Vec<Option<std::path::PathBuf>> {
        let Some(location) = self.navigation.read(cx).current() else {
            return Vec::new();
        };
        if let Some(outer) = location.outer() {
            // The host path of the archive file has drop targets; the archive's own segments do not.
            let sources = self.sources.read(cx);
            let mut targets = Vec::new();
            if let Some(mut path) = sources
                .host_root(outer.source())
                .map(std::path::Path::to_path_buf)
            {
                for (depth, crumb) in outer.crumbs().iter().enumerate() {
                    if depth > 0 {
                        path.push(crumb.name.as_ref());
                    }
                    targets.push(Some(path.clone()));
                }
            }
            targets.resize(
                location
                    .outer_depth()
                    .saturating_add(location.crumbs().len()),
                None,
            );
            return targets;
        }
        let Some(root) = self.sources.read(cx).host_root(location.source()) else {
            return vec![None; location.crumbs().len()];
        };
        let mut path = root.to_path_buf();
        location
            .crumbs()
            .iter()
            .enumerate()
            .map(|(depth, crumb)| {
                if depth > 0 {
                    path.push(crumb.name.as_ref());
                }
                Some(path.clone())
            })
            .collect()
    }

    /// "Open": goes to the segment's folder.
    fn context_open(&mut self, _: &context::Open, _: &mut Window, cx: &mut Context<Self>) {
        let depth = self.depth;
        self.navigation
            .update(cx, |navigation, cx| navigation.go_to_crumb(depth, cx));
    }

    /// "Copy path": the segment's folder, as a path of this computer on the host.
    fn context_copy_path(
        &mut self,
        _: &context::CopyFolderPath,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(location) = self.navigation.read(cx).current().cloned() else {
            return;
        };
        let depth = self.depth;
        let host_root = self
            .sources
            .read(cx)
            .host_root(location.source())
            .map(std::path::Path::to_path_buf);
        let crumbs = location.crumbs();
        let text = match host_root {
            Some(mut path) => {
                for crumb in crumbs.iter().take(depth + 1).skip(1) {
                    path.push(crumb.name.as_ref());
                }
                path.display().to_string()
            }
            None => crumbs
                .iter()
                .take(depth + 1)
                .map(|crumb| crumb.name.as_ref())
                .collect::<Vec<_>>()
                .join("/"),
        };
        let text = crate::format::quoted_path(&text);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// "Properties": the segment's folder, or its volume for the first segment.
    fn context_properties(
        &mut self,
        _: &context::Properties,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(location) = self.navigation.read(cx).current().cloned() else {
            return;
        };
        let source = location.source();
        let depth = self.depth;
        let Some(at) = location.ancestor(depth) else {
            return;
        };
        let (target, request) = match depth.checked_sub(1).and_then(|up| location.ancestor(up)) {
            Some(parent) => {
                let host_path = self
                    .sources
                    .read(cx)
                    .host_root(source)
                    .map(std::path::Path::to_path_buf)
                    .map(|mut path| {
                        for crumb in at.crumbs().iter().skip(1) {
                            path.push(crumb.name.as_ref());
                        }
                        path
                    });
                let target = PropertiesTarget::Item {
                    source,
                    parent: parent.node(),
                    node: at.node(),
                    name: at.name().clone(),
                };
                let request = Request {
                    from: Some(parent),
                    host_path,
                    folder: true,
                    selection_total: None,
                    measure: None,
                };
                (target, request)
            }
            None => (PropertiesTarget::Volume { source }, Request::default()),
        };
        PropertiesWindows::open_here(target, request, cx);
    }
}

impl TitleBar {
    /// A hover listener for `control`.
    fn hover_of(
        &self,
        control: Control,
        cx: &mut Context<Self>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let index = control as usize;
        cx.listener(move |this, over: &bool, _, cx| {
            if let Some(slot) = this.hover.get_mut(index) {
                *slot = Some(*over);
            }
            cx.notify();
        })
    }

    /// The right cluster: Settings, then Minimize, Maximize or Restore, and Close. macOS keeps
    /// its traffic lights and draws only Settings.
    fn window_cluster(
        &self,
        colors: Colors,
        reduced: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_windows = cfg!(target_os = "windows");
        let hover = self.hover;
        let spec = |id, glyph, control: Control| ControlSpec {
            id,
            glyph,
            previous: None,
            swap: false,
            state: false,
            tone: Tone::Rest,
            area: None,
            hover: hover.get(control as usize).copied().flatten(),
        };
        let settings = window_control(
            spec("settings", icon::GEAR, Control::Settings),
            colors,
            reduced,
            self.hover_of(Control::Settings, cx),
            // The same call the Ctrl+, action makes.
            Some(Box::new(|_, _, cx| crate::views::settings::open(cx))),
        );
        let cluster = div()
            .flex()
            .flex_row()
            .flex_none()
            .h(size::TAB_BAR)
            // The caption buttons share the controls' centre line (X3 item 7).
            .items_center()
            .child(settings);
        if cfg!(target_os = "macos") {
            return cluster.mr(space::S4);
        }
        let maximize = if window.is_maximized() {
            icon::RESTORE
        } else {
            icon::MAXIMIZE
        };
        // On Windows the control area makes the system act on the click; elsewhere a handler does.
        let area = |area| is_windows.then_some(area);
        let click = |act: fn(&mut Window, &mut App)| -> Option<ClickHandler> {
            (!is_windows).then(|| {
                Box::new(move |_: &ClickEvent, window: &mut Window, cx: &mut App| act(window, cx))
                    as ClickHandler
            })
        };
        cluster
            .child(window_control(
                ControlSpec {
                    area: area(WindowControlArea::Min),
                    ..spec("minimize", icon::MINIMIZE, Control::Minimize)
                },
                colors,
                reduced,
                self.hover_of(Control::Minimize, cx),
                click(|window, _| window.minimize_window()),
            ))
            .child(window_control(
                ControlSpec {
                    area: area(WindowControlArea::Max),
                    ..spec("maximize", maximize, Control::Maximize)
                },
                colors,
                reduced,
                self.hover_of(Control::Maximize, cx),
                click(|window, _| window.zoom_window()),
            ))
            .child(window_control(
                ControlSpec {
                    tone: Tone::Close,
                    area: area(WindowControlArea::Close),
                    ..spec("close", icon::CLOSE, Control::Close)
                },
                colors,
                reduced,
                self.hover_of(Control::Close, cx),
                click(|window, cx| {
                    crate::views::aux_window::close_from_system(window, cx);
                }),
            ))
    }
}

/// Back or forward: a square button that is inert when `enabled` is false.
fn nav_button(
    id: &'static str,
    glyph: &'static str,
    enabled: bool,
    colors: Colors,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let button = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size::CONTROL)
        .rounded(radius::row())
        // A button is not part of the bar's drag area.
        .occlude()
        .child(
            svg()
                .path(glyph)
                .size(metrics::ICON_SMALL)
                .text_color(if enabled { colors.ink } else { colors.ink3 }),
        );
    if enabled {
        button
            .cursor_pointer()
            .hover(|style| style.bg(colors.hover))
            .active(|style| style.bg(colors.field))
            .on_click(on_click)
    } else {
        button
    }
}

/// How a window control's glyph is toned.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Secondary ink.
    Rest,
    /// A toggle that is on: primary ink.
    On,
    /// The close button: its hover fill is the system red and its glyph turns white.
    Close,
}

/// What one window control looks like and does.
pub struct ControlSpec {
    pub id: &'static str,
    pub glyph: &'static str,
    /// The glyph this one replaced, cross-faded out when `swap` is set.
    pub previous: Option<&'static str>,
    /// Plays the cross-fade between `previous` and `glyph`.
    pub swap: bool,
    /// Which of a toggle's two states is shown; keys the cross-fade so it replays on a change.
    pub state: bool,
    pub tone: Tone,
    /// Set on Windows for minimize, maximize and close: Windows acts on the click.
    pub area: Option<WindowControlArea>,
    /// Whether the pointer is over it; `None` before it first was.
    pub hover: Option<bool>,
}

/// A click handler.
pub type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A window control: a 46 by 32 hit box, a hover fill that fades in and out over the fastest
/// motion token, and a glyph that cross-fades when it changes (the pin and full screen buttons)
/// or, for close, turns white with the fill. Every control is `occlude`d: the bar's caption layer
/// comes first in paint order and would otherwise win the hit test (see `caption_drag`).
pub fn window_control(
    spec: ControlSpec,
    colors: Colors,
    reduced: bool,
    on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
    on_click: Option<ClickHandler>,
) -> AnyElement {
    let animation = motion::timing_for(motion::QUICK, reduced).animation();
    let close = spec.tone == Tone::Close;
    let fill = if close {
        colors.caption_close_hover
    } else {
        colors.hover
    };
    let rest = if spec.tone == Tone::On {
        colors.ink
    } else {
        colors.ink2
    };
    let hovered = spec.hover == Some(true);

    // The glyph layers: path, colour, and the opacity it fades to (none: it does not fade).
    let mut layers: Vec<(&'static str, Hsla, Option<bool>)> = Vec::new();
    let key = if close {
        if spec.hover.is_some() {
            layers.push((spec.glyph, rest, Some(!hovered)));
            layers.push((spec.glyph, colors.on_mark, Some(hovered)));
        } else {
            layers.push((spec.glyph, rest, None));
        }
        usize::from(hovered)
    } else {
        match spec.previous {
            Some(previous) if spec.swap => {
                layers.push((previous, rest, Some(false)));
                layers.push((spec.glyph, rest, Some(true)));
            }
            _ => layers.push((spec.glyph, rest, None)),
        }
        usize::from(spec.state)
    };
    let mut glyph = div().relative().flex_none().size(metrics::ICON_CAPTION);
    for (index, (path, color, fades_to)) in layers.into_iter().enumerate() {
        let layer = div().absolute().top_0().left_0().size_full().child(
            svg()
                .path(path)
                .size(metrics::ICON_CAPTION)
                .text_color(color),
        );
        glyph = match fades_to {
            None => glyph.child(layer),
            Some(visible) => glyph.child(layer.with_animation(
                (
                    SharedString::from(format!("{}-glyph-{index}", spec.id)),
                    key,
                ),
                animation.clone(),
                move |layer, t| layer.opacity(if visible { t } else { 1.0 - t }),
            )),
        };
    }

    let mut button = div()
        .id(spec.id)
        .group(spec.id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(metrics::CAPTION_BUTTON_WIDTH)
        .h(metrics::CAPTION_BUTTON_HEIGHT)
        .occlude()
        .on_hover(on_hover);
    if let Some(area) = spec.area {
        button = button.window_control_area(area);
    }
    // Elsewhere than Windows the button takes the click itself and darkens while pressed.
    let pressable = on_click.is_some() && !close;
    if let Some(on_click) = on_click {
        button = button.cursor_pointer().on_click(on_click);
        if pressable {
            button = button.active(|style| style.bg(colors.field));
        }
    }
    // The hover fill is a layer of its own. An animation wrapper's key is part of the element ids
    // under it, so wrapping the button gave it fresh state at every hover change, and a pointer
    // that left before moving again never got `on_hover(false)` (X6 Z2).
    if let Some(over) = spec.hover {
        let mut layer = div().id("fill").absolute().top_0().left_0().size_full();
        if pressable {
            layer = layer.group_active(spec.id, |style| style.bg(colors.field));
        }
        button = button.child(layer.with_animation(
            (
                SharedString::from(format!("{}-fill", spec.id)),
                usize::from(over),
            ),
            animation,
            move |layer, t| layer.bg(fill.opacity(if over { t } else { 1.0 - t })),
        ));
    }
    button.child(glyph).into_any_element()
}

/// The hairline between the app's controls and the caption buttons.
pub fn caption_divider(colors: Colors) -> Div {
    div()
        .flex_none()
        .mt(space::S8)
        .w(metrics::CAPTION_DIVIDER_WIDTH)
        .h(metrics::CAPTION_DIVIDER_HEIGHT)
        .mx(space::S4)
        .bg(colors.line)
        .occlude()
}

impl Render for TitleBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let navigation = self.navigation.read(cx);
        let can_go_back = navigation.can_go_back();
        let can_go_forward = navigation.can_go_forward();
        let names: Vec<SharedString> = navigation
            .current()
            .map(|location| location.flat_names())
            .unwrap_or_default();
        // Inside an archive the segment after the host path is the archive itself.
        let archive_at = navigation
            .current()
            .filter(|location| location.outer().is_some())
            .map(|location| location.outer_depth());

        let is_macos = cfg!(target_os = "macos");
        let reduced = motion::reduced(cx);
        let left_padding = if is_macos {
            metrics::TRAFFIC_LIGHT_SPACE
        } else {
            metrics::ROW_PADDING
        };

        let go_to_crumb = {
            let navigation = self.navigation.clone();
            move |depth: usize, _: &mut Window, cx: &mut App| {
                navigation.update(cx, |navigation, cx| navigation.go_to_flat_crumb(depth, cx));
            }
        };

        let this = cx.entity();
        let edit_bar = this.clone();
        let on_crumb_menu =
            move |depth: usize, at: Point<Pixels>, window: &mut Window, cx: &mut App| {
                this.update(cx, |bar, cx| bar.open_crumb_menu(depth, at, window, cx));
            };
        let editing = self.path_field.read(cx).is_editing();
        // The upper row: the tabs, a drag area of at least `TAB_DRAG_GAP`, then the caption
        // buttons. Its drag layer comes first in paint order; everything that takes a click
        // occludes it.
        let tab_row = div()
            .id("tab-row")
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .relative()
            .w_full()
            .h(size::TAB_BAR)
            .pl(left_padding)
            .map(|bar| crate::views::aux_window::caption_drag(bar, window))
            .child(self.tab_strip.clone())
            .child(div().flex_1().h_full().min_w(size::TAB_DRAG_GAP))
            .child(self.window_cluster(colors, reduced, window, cx));
        let nav_row = div()
            .id("nav-row")
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .relative()
            .w_full()
            .h(size::TOP_BAR)
            .pl(metrics::ROW_PADDING)
            .gap(space::S4)
            .child(nav_button(
                "back",
                icon::BACK,
                can_go_back,
                colors,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.navigation
                        .update(cx, |navigation, cx| navigation.go_back(cx));
                }),
            ))
            .child(nav_button(
                "forward",
                icon::FORWARD,
                can_go_forward,
                colors,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.navigation
                        .update(cx, |navigation, cx| navigation.go_forward(cx));
                }),
            ))
            // The breadcrumb takes the free width and shrinks first, which pushes the field to
            // the right edge: the path runs all the way to the search field.
            .child(if editing {
                // The field stops at its widest; a spacer takes the rest so the search field
                // stays at the right edge.
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_w_0()
                    .child(self.path_field.clone())
                    .child(div().flex_1())
                    .into_any_element()
            } else {
                Breadcrumb::new(names, go_to_crumb)
                    .archive_at(archive_at)
                    .drop_targets(self.crumb_host_paths(cx))
                    .on_context_menu(on_crumb_menu)
                    .on_edit(move |window, cx| {
                        edit_bar.update(cx, |bar, cx| bar.edit_path(window, cx));
                    })
                    .window_drag()
                    .into_any_element()
            })
            .child(
                div()
                    .flex_none()
                    .mr(space::S8)
                    .occlude()
                    .child(self.search_field.clone()),
            )
            // Out of the row's flow, so the gap does not open while the menu is shown.
            .children(self.menu.entity().map(|menu| div().absolute().child(menu)));
        div()
            .id("titlebar")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::context_open))
            .on_action(cx.listener(Self::context_copy_path))
            .on_action(cx.listener(Self::context_properties))
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .child(tab_row)
            .child(nav_row)
    }
}

#[cfg(test)]
mod window_control_hover {
    use gpui::{Modifiers, TestAppContext, point, px};

    use super::*;
    use crate::theme::{self, Theme};

    /// One window control at the window's top-left, remembering its hover as the bar does.
    struct Probe {
        hover: Option<bool>,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let colors = Theme::get(cx).colors;
            let spec = ControlSpec {
                id: "minimize",
                glyph: icon::MINIMIZE,
                previous: None,
                swap: false,
                state: false,
                tone: Tone::Rest,
                area: None,
                hover: self.hover,
            };
            let on_hover = cx.listener(|this: &mut Self, over: &bool, _, cx| {
                this.hover = Some(*over);
                cx.notify();
            });
            div()
                .flex()
                .items_start()
                .size_full()
                .child(window_control(spec, colors, false, on_hover, None))
        }
    }

    /// X6 Z2: a fast exit is one move onto the button and the next one already outside.
    #[gpui::test]
    fn one_move_in_and_one_out_leaves_no_hover(cx: &mut TestAppContext) {
        cx.update(|cx| {
            // Fonts may not load in a test; the palette is installed first.
            theme::init(cx).ok();
        });
        let (probe, cx) = cx.add_window_view(|_, _| Probe { hover: None });
        cx.run_until_parked();
        cx.simulate_mouse_move(point(px(10.), px(10.)), None, Modifiers::default());
        assert_eq!(probe.read_with(cx, |probe, _| probe.hover), Some(true));
        cx.simulate_mouse_move(point(px(300.), px(300.)), None, Modifiers::default());
        assert_eq!(probe.read_with(cx, |probe, _| probe.hover), Some(false));
    }
}
