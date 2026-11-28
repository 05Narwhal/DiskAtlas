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

//! The editable path (`x1-explorer-parity.md` 3.4): the breadcrumb turns into a text field
//! holding the full path. Enter goes there, Escape gives the breadcrumb back, a path that
//! cannot be used shakes the field once and says why under it.
//!
//! The text is a [`RenameEdit`] (the single-line editor the in-place rename already uses), so
//! caret, selection and deletion are the tested ones. Mouse placement of the caret and folder
//! completion are not built yet.

use std::path::PathBuf;

use gpui::{
    AnimationExt, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyDownEvent, Render, SharedString, Window, div, prelude::*,
};

use crate::components::rename_text::rename_text;
use crate::state::navigation::{Crumb, Location, Navigation};
use crate::state::path_input::{self, Env, Place};
use crate::state::rename::RenameEdit;
use crate::state::sources::Sources;
use crate::theme::{
    Colors, Theme, metrics,
    motion::{self, QUICK},
    scale::{size, space, text},
};

/// How far the field jumps for a refused path, to each side, in the shake.
const SHAKE: f32 = 4.0;

/// The field left editing: after a successful jump, or when it was cancelled.
pub struct Closed;

impl EventEmitter<Closed> for PathField {}

/// The text field that replaces the crumbs while a path is typed.
pub struct PathField {
    navigation: Entity<Navigation>,
    sources: Entity<Sources>,
    focus: FocusHandle,
    edit: Option<RenameEdit>,
    /// Why the last path was refused, shown under the field.
    error: Option<SharedString>,
    /// Counts refusals, so each one restarts the shake.
    shakes: usize,
    /// The newest jump asked for; an answer for an older one is dropped.
    generation: u64,
    /// Ends editing when the focus moves elsewhere (a click on another control, Tab).
    blur: Option<gpui::Subscription>,
    /// Width the field was last laid out at, and the one it animates from; the epoch restarts
    /// the width animation when the text needs a different width.
    width_from: f32,
    width_to: f32,
    width_epoch: usize,
}

impl PathField {
    pub fn new(
        navigation: Entity<Navigation>,
        sources: Entity<Sources>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            navigation,
            sources,
            focus: cx.focus_handle(),
            edit: None,
            error: None,
            shakes: 0,
            generation: 0,
            blur: None,
            width_from: 0.0,
            width_to: 0.0,
            width_epoch: 0,
        }
    }

    /// True while the field replaces the crumbs.
    pub fn is_editing(&self) -> bool {
        self.edit.is_some()
    }

    /// Turns the crumbs into the field, holding the full path, selected.
    pub fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.current_text(cx);
        let mut edit = RenameEdit::new(&text);
        edit.select_all();
        self.edit = Some(edit);
        self.error = None;
        window.focus(&self.focus);
        // Without this the field stayed open when the focus went elsewhere.
        let focus = self.focus.clone();
        self.blur = Some(cx.on_blur(&focus, window, |this, _, cx| {
            if this.edit.is_some() {
                this.close(cx);
            }
        }));
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.edit = None;
        self.error = None;
        self.blur = None;
        self.generation += 1;
        cx.emit(Closed);
        cx.notify();
    }

    /// The path of the folder shown, in the form the field accepts back.
    fn current_text(&self, cx: &App) -> String {
        let navigation = self.navigation.read(cx);
        let Some(location) = navigation.current() else {
            return String::new();
        };
        let names: Vec<&str> = location
            .crumbs()
            .iter()
            .map(|crumb| crumb.name.as_ref())
            .collect();
        if let Some(outer) = location.outer() {
            let Some(host) = self.sources.read(cx).host_path_of(outer) else {
                return names.join("/");
            };
            return crate::state::archives::archive_path_text(&host, &names);
        }
        match self.sources.read(cx).host_root(location.source()) {
            Some(root) => {
                let mut path = root.to_path_buf();
                for name in names.iter().skip(1) {
                    path.push(name);
                }
                path.display().to_string()
            }
            None => names.join("/"),
        }
    }

    fn refuse(&mut self, reason: String, cx: &mut Context<Self>) {
        self.error = Some(reason.into());
        self.shakes += 1;
        cx.notify();
    }

    /// Enter: read the text, find the place, walk to the folder off the UI thread, go there.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.edit else { return };
        let home = dirs_home();
        let env = Env {
            home: home.as_deref(),
            var: &|name| std::env::var(name).ok(),
            shell: &|name| crate::platform::shell::known_folder(name),
        };
        let target = match path_input::parse(edit.text(), &env) {
            Ok(target) => target,
            Err(error) => return self.refuse(error.message(), cx),
        };
        let planned = {
            let sources = self.sources.read(cx);
            let places: Vec<Place> = sources
                .items()
                .iter()
                .filter(|source| source.availability.is_browsable())
                .map(|source| Place {
                    source: source.id,
                    label: source.label.to_string(),
                    root: sources.host_root(source.id).map(PathBuf::from),
                })
                .collect();
            path_input::plan(&target, &places)
        };
        // A host folder outside every open place becomes a place of its own, as a pinned folder does.
        let (source_id, names) = match (planned, &target) {
            (Ok(planned), _) => planned,
            (Err(path_input::PathError::NoPlace), path_input::Target::Host(path)) => {
                let opened = self
                    .sources
                    .update(cx, |sources, cx| sources.open_host_folder(path.clone(), cx));
                match opened {
                    Some(id) => (id, Vec::new()),
                    None => return self.refuse(path_input::PathError::NoPlace.message(), cx),
                }
            }
            (Err(error), _) => return self.refuse(error.message(), cx),
        };
        let Some(source) = self.sources.read(cx).source(source_id) else {
            return self.refuse(path_input::PathError::NoPlace.message(), cx);
        };
        let root = Location::root(source);
        let fs = source.fs.clone();
        let start = root.node();
        self.generation += 1;
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            let walked = cx
                .background_spawn(async move {
                    let mut crumbs = Vec::with_capacity(names.len());
                    let mut dir = start;
                    for name in names {
                        let node = fs.lookup(dir, &name).ok().flatten()?;
                        crumbs.push(Crumb {
                            node,
                            name: name.into(),
                        });
                        dir = node;
                    }
                    Some(crumbs)
                })
                .await;
            this.update_in(cx, |this, _, cx| {
                if this.generation != generation {
                    return;
                }
                let location = walked.and_then(|walked| {
                    let mut crumbs = root.crumbs().to_vec();
                    crumbs.extend(walked);
                    root.with_crumbs(crumbs)
                });
                match location {
                    Some(location) => {
                        this.navigation
                            .update(cx, |navigation, cx| navigation.navigate(location, cx));
                        this.close(cx);
                    }
                    None => this.refuse(path_input::PathError::NotFound.message(), cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let shift = modifiers.shift;
        let command = modifiers.secondary();
        let Some(edit) = self.edit.as_mut() else {
            return;
        };
        match keystroke.key.as_str() {
            "enter" => return self.submit(window, cx),
            "escape" => return self.close(cx),
            "left" if modifiers.control || modifiers.alt => edit.word_left(shift),
            "right" if modifiers.control || modifiers.alt => edit.word_right(shift),
            "backspace" if modifiers.control || modifiers.alt => edit.delete_word_back(),
            "delete" if modifiers.control || modifiers.alt => edit.delete_word_forward(),
            "left" => edit.left(shift),
            "right" => edit.right(shift),
            "home" => edit.home(shift),
            "end" => edit.end(shift),
            "backspace" => edit.backspace(),
            "delete" => edit.delete(),
            "a" if command => edit.select_all(),
            "v" if command => {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    // One line: a pasted line break would end the path, not continue it.
                    edit.insert(pasted.lines().next().unwrap_or_default());
                }
            }
            "c" | "x" if command => {
                let range = edit.selection();
                if !range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(edit.text()[range].to_owned()));
                    if keystroke.key == "x" {
                        edit.backspace();
                    }
                }
            }
            _ if modifiers.control || modifiers.alt || modifiers.platform => return,
            _ => match crate::state::rename::typed(keystroke) {
                Some(typed) => edit.insert(typed),
                None => return,
            },
        }
        self.error = None;
        cx.stop_propagation();
        cx.notify();
    }
}

/// The user's home folder.
fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

impl Focusable for PathField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PathField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors: Colors = Theme::get(cx).colors;
        let Some(edit) = &self.edit else {
            return div().into_any_element();
        };
        // X3 item 20: the field is as wide as its text (never narrower than a usable minimum);
        // the bar's row shrinks it when there is no more room, and the end is kept in view.
        let wanted = {
            let style = window.text_style();
            let font_size = text::BODY.size;
            let text = edit.text().to_owned();
            let run = gpui::TextRun {
                len: text.len(),
                font: style.font(),
                color: colors.ink,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let measured = f32::from(
                window
                    .text_system()
                    .shape_line(SharedString::from(text), font_size, &[run], None)
                    .width,
            );
            // Room for the caret, the field's border and padding, and the container's padding.
            let chrome =
                2.0 * f32::from(space::S8) + 2.0 * f32::from(metrics::HAIRLINE) * 5.0 + 4.0;
            (measured + chrome).clamp(f32::from(metrics::PATH_FIELD_MIN_WIDTH), 4000.0)
        };
        if (wanted - self.width_to).abs() > 0.5 {
            self.width_from = if self.width_to == 0.0 {
                wanted
            } else {
                self.width_to
            };
            self.width_to = wanted;
            self.width_epoch += 1;
        }
        // Text wider than the least width: if the bar shrinks the box, the start is clipped so the
        // caret at the end stays in view. Shorter text starts at the left of its box.
        let fills = wanted > f32::from(metrics::PATH_FIELD_MIN_WIDTH) + 0.5;
        let (width_from, width_to, width_epoch) =
            (self.width_from, self.width_to, self.width_epoch);
        let reduced = motion::reduced(cx);
        let timing = motion::timing_for(QUICK, reduced);
        let shakes = self.shakes;
        let error = self.error.clone();
        let field = div()
            .id("path-field")
            .track_focus(&self.focus)
            // A click outside the field ends editing; a click on empty chrome moves no focus.
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.key_down(event, window, cx);
            }))
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .h(size::CONTROL)
            .text_size(text::BODY.size)
            .when(fills, |field| field.justify_end())
            .child(
                rename_text(
                    "path-field-text",
                    edit,
                    &colors,
                    reduced,
                    false,
                    true,
                    Some(std::rc::Rc::new(cx.listener(
                        |this: &mut Self,
                         pointer: &crate::components::text_line::FieldPointer,
                         _,
                         cx| {
                            if let Some(edit) = &mut this.edit {
                                pointer.apply(edit);
                                cx.notify();
                            }
                        },
                    ))),
                )
                .w_full()
                .h_full()
                .when(fills, |text| text.justify_end()),
            );
        let field = if shakes > 0 && !reduced && !timing.duration.is_zero() {
            field
                .with_animation(
                    ("path-shake", shakes),
                    timing.animation(),
                    |field, delta| {
                        // Out, back, out the other way, home: one period of a sine.
                        let offset = SHAKE * (delta * std::f32::consts::TAU).sin();
                        field.relative().left(gpui::px(offset))
                    },
                )
                .into_any_element()
        } else {
            field.into_any_element()
        };
        div()
            .flex_shrink()
            .min_w_0()
            .px(space::S8)
            .flex()
            .flex_col()
            .justify_center()
            .child(field)
            .children(error.map(|reason| {
                div()
                    .absolute()
                    .top(size::CONTROL + space::S8)
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child(reason)
            }))
            .with_animation(
                ("path-width", width_epoch),
                timing.animation(),
                move |container, t| container.w(gpui::px(width_from + (width_to - width_from) * t)),
            )
            .into_any_element()
    }
}
