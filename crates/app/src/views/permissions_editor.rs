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

//! The "Edit permissions" window of an item on an NTFS volume under write
//! (`y3-ntfs-write.md` 7.4): the draft of [`crate::state::permissions_edit`] drawn as the
//! Security tab draws it, and Apply. One item is written at once; a folder whose change reaches
//! what is inside asks first and runs in the transfer queue.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use disk_atlas_lib::fs::ntfs::security::below::Below;
use disk_atlas_lib::fs::ntfs::security::{Descriptor, Sid};
use disk_atlas_lib::fs::{DirBatch, DirProgress, FileSystem, NodeId};
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ClickEvent, Context, Div, ElementId, Entity,
    FocusHandle, Focusable, KeyDownEvent, PromptLevel, Render, SharedString, Stateful, Window, div,
    prelude::*, px, size, svg, transparent_black,
};

use crate::components::modal;
use crate::components::rename_text::rename_text;
use crate::keymap::{BUTTON, RENAMING, controls, host_ops, workspace};
use crate::platform::accounts::{account_name, account_sid};
use crate::state::permissions::Lookup;
use crate::state::permissions_edit::{COMMON, Draft, Entry, Inheritance, Right, principal_from};
use crate::state::portable::PortableWriter;
use crate::state::rename::RenameEdit;
use crate::state::transfers::{PermissionsChanged, Place, Spec, Transfers, Work};
use crate::theme::{
    Colors, Icon, Theme, fonts, metrics, motion,
    scale::{radius, size as sizes, space, text},
};
use crate::views::aux_window::{self, AuxOptions};

/// The most characters of the account field.
const MAX_ACCOUNT: usize = 256;

/// What the window is opened for.
pub struct EditorRequest {
    /// The item's name.
    pub name: String,
    /// The item.
    pub node: NodeId,
    /// The folder it is in, when known; none for the volume's top folder.
    pub parent: Option<NodeId>,
    /// The item is a folder.
    pub folder: bool,
    /// The item is the volume's top folder.
    pub root: bool,
    /// The mounted volume.
    pub fs: Arc<dyn FileSystem>,
    /// Its write side.
    pub writer: PortableWriter,
    /// The queue a change that reaches inside a folder runs in.
    pub transfers: Entity<Transfers>,
    /// The volume's device and name, for the queue.
    pub place: Place,
}

/// What the volume said about the item.
struct Loaded {
    draft: Draft,
    /// Account names by SID text, for the SIDs this computer can name.
    accounts: HashMap<String, String>,
    /// The folder has something inside.
    has_children: bool,
}

enum Phase {
    Loading,
    Failed(SharedString),
    Ready(Box<Loaded>),
}

/// A control the keyboard can stop on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    Row(usize),
    Box(bool, Right),
    Remove,
    Field,
    Add,
    MakeOwner,
    Common(usize),
    Inherit(u8),
    Replace,
    Cancel,
    Apply,
}

/// The window's body.
pub struct PermissionsEditor {
    request: EditorRequest,
    phase: Phase,
    /// The row whose boxes are shown.
    selected: usize,
    account: RenameEdit,
    /// Why the last Add or Apply did nothing.
    error: Option<SharedString>,
    /// A write or the confirmation is under way.
    busy: bool,
    focus: FocusHandle,
    stops: HashMap<Stop, FocusHandle>,
}

/// Opens the window.
pub fn open(request: EditorRequest, cx: &mut App) {
    let options = AuxOptions {
        bounds_key: "window.permissions",
        title: format!("Permissions for {}", request.name).into(),
        size: size(metrics::PROPERTIES_WIDTH, metrics::PROPERTIES_HEIGHT),
        min_size: size(
            metrics::PROPERTIES_MIN_WIDTH,
            metrics::PROPERTIES_MIN_HEIGHT,
        ),
        cascade: true,
        minimizable: false,
        pin_setting: None,
        full_screen: false,
    };
    let opened = aux_window::open(options, cx, move |_, cx| {
        cx.new(|cx| PermissionsEditor::new(request, cx))
    });
    if let Err(error) = opened {
        tracing::warn!("the permissions window did not open: {error:#}");
    }
}

/// Reads the item's descriptor, its parent's and the names of their accounts. Blocking.
fn load(
    fs: &dyn FileSystem,
    node: NodeId,
    parent: Option<NodeId>,
    folder: bool,
) -> Result<Loaded, String> {
    let read = |node| -> Result<Option<Descriptor>, String> {
        let raw = fs.security(node).map_err(|error| error.to_string())?;
        raw.map(|raw| Descriptor::parse(&raw).map_err(|error| error.to_string()))
            .transpose()
    };
    let own = read(node)?.ok_or("This item has no permissions to edit.")?;
    // A parent that cannot be read only takes "inherit again" away.
    let above = parent.and_then(|parent| read(parent).ok().flatten());
    let mut lookup = Lookup::default();
    lookup.name_trustees(&own, account_name);
    let has_children = folder && {
        let mut stream = fs.read_dir(node).map_err(|error| error.to_string())?;
        let mut batch = DirBatch::default();
        // Only a listing that ended with nothing is an empty folder: a batch may be empty with
        // more to come, and an unreadable folder counts as full (the walk says what it cannot do).
        match stream.next_batch(&mut batch, 1) {
            Ok(DirProgress::Done) => batch.iter().next().is_some(),
            _ => true,
        }
    };
    Ok(Loaded {
        draft: Draft::new(own, folder, above),
        accounts: lookup.accounts,
        has_children,
    })
}

/// The name shown for `sid`.
fn name_of(sid: &Sid, accounts: &HashMap<String, String>) -> SharedString {
    if let Some(name) = sid.well_known_name() {
        return name.into();
    }
    let text = sid.to_string();
    accounts.get(&text).cloned().unwrap_or(text).into()
}

/// What the confirmation of a change that reaches inside `name` says.
fn confirm_detail(replace: bool, root: bool) -> String {
    let mut detail = if replace {
        "Every item inside loses its own permissions and takes the ones from here, items that \
         stopped inheriting included."
            .to_owned()
    } else {
        "The items inside take the new permissions and keep their own. Items that stopped \
         inheriting are left as they are."
            .to_owned()
    };
    if replace && root {
        detail.push_str(
            " This reaches the Recycle Bin too: files already deleted by any user take these \
             permissions.",
        );
    }
    detail.push_str(" This cannot be undone.");
    detail
}

impl PermissionsEditor {
    fn new(request: EditorRequest, cx: &mut Context<Self>) -> Self {
        let (fs, node, parent, folder) = (
            Arc::clone(&request.fs),
            request.node,
            request.parent,
            request.folder,
        );
        let task = cx
            .background_executor()
            .spawn(async move { load(fs.as_ref(), node, parent, folder) });
        cx.spawn(async move |this, cx| {
            let loaded = task.await;
            this.update(cx, |this, cx| {
                this.phase = match loaded {
                    Ok(loaded) => Phase::Ready(Box::new(loaded)),
                    Err(error) => Phase::Failed(error.into()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self {
            request,
            phase: Phase::Loading,
            selected: 0,
            account: RenameEdit::new(""),
            error: None,
            busy: false,
            focus: cx.focus_handle(),
            stops: HashMap::new(),
        }
    }

    fn loaded(&mut self) -> Option<&mut Loaded> {
        match &mut self.phase {
            Phase::Ready(loaded) => Some(loaded),
            _ => None,
        }
    }

    /// Changes the draft; the last error is stale then.
    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Draft)) {
        if self.busy {
            return;
        }
        if let Some(loaded) = self.loaded() {
            change(&mut loaded.draft);
            self.error = None;
            cx.notify();
        }
    }

    /// Adds the typed account to the list, or gives it the item (`owner`). The computer is asked
    /// for the name off the UI thread: a domain account can mean a network round trip.
    fn take_account(&mut self, owner: bool, cx: &mut Context<Self>) {
        let typed = self.account.text().trim().to_owned();
        if typed.is_empty() || self.busy || self.loaded().is_none() {
            return;
        }
        let task = cx.background_executor().spawn(async move {
            let sid = principal_from(&typed, account_sid);
            let name = sid.as_ref().and_then(account_name);
            (typed, sid, name)
        });
        cx.spawn(async move |this, cx| {
            let (typed, sid, name) = task.await;
            this.update(cx, |this, cx| {
                match sid {
                    Some(sid) => {
                        this.account = RenameEdit::new("");
                        this.use_principal(sid, name, owner, cx);
                    }
                    None => {
                        this.error = Some(
                            if cfg!(windows) {
                                format!("This computer knows no account \u{201c}{typed}\u{201d}.")
                            } else {
                                "Type the account's SID (S-1-\u{2026}).".to_owned()
                            }
                            .into(),
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn use_principal(
        &mut self,
        sid: Sid,
        name: Option<String>,
        owner: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(name) = name
            && let Some(loaded) = self.loaded()
        {
            loaded.accounts.insert(sid.to_string(), name);
        }
        if owner {
            self.edit(cx, |draft| draft.set_owner(sid));
        } else {
            let mut at = self.selected;
            self.edit(cx, |draft| at = draft.add(&sid));
            self.selected = at;
        }
    }

    fn account_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let typed = if modifiers.secondary() && keystroke.key == "v" {
            cx.read_from_clipboard().and_then(|item| item.text())
        } else if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        } else if keystroke.key == "space" {
            // GPUI 0.2.2 on Windows gives Space no `key_char`.
            Some(" ".to_owned())
        } else {
            keystroke.key_char.clone()
        };
        let Some(typed) = typed else {
            return;
        };
        let room = MAX_ACCOUNT.saturating_sub(self.account.text().chars().count());
        let fits: String = typed
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(room)
            .collect();
        if !fits.is_empty() {
            self.account.insert(&fits);
            self.error = None;
            cx.notify();
        }
    }

    // ---- applying ----

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(loaded) = self.loaded() else {
            return;
        };
        if !loaded.draft.changed() || loaded.draft.problem().is_some() {
            return;
        }
        let replace = loaded.draft.replace();
        let walk = loaded.has_children && loaded.draft.reaches_below();
        let bytes = match loaded.draft.bytes() {
            Ok(bytes) => bytes,
            Err(error) => {
                self.error = Some(error.to_string().into());
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        if walk {
            let mode = if replace {
                Below::Replace
            } else {
                Below::Propagate
            };
            self.confirm_walk(bytes, mode, window, cx);
        } else {
            self.write_one(bytes, window, cx);
        }
    }

    fn write_one(&mut self, bytes: Vec<u8>, window: &mut Window, cx: &mut Context<Self>) {
        let writer = self.request.writer.clone();
        let node = self.request.node;
        let task = cx
            .background_executor()
            .spawn(async move { writer.set_security(node, &bytes) });
        cx.spawn_in(window, async move |this, cx| {
            let written = task.await;
            // The volume may hold part of the change even after a failure.
            cx.update(|_, cx| PermissionsChanged::announce(cx)).ok();
            this.update_in(cx, |this, window, cx| match written {
                Ok(()) => aux_window::close_window(window, cx),
                Err(error) => {
                    this.busy = false;
                    this.error = Some(format!("Could not change the permissions: {error}.").into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn confirm_walk(
        &mut self,
        bytes: Vec<u8>,
        mode: Below,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let replace = mode == Below::Replace;
        let message = format!(
            "Change the permissions of everything in \u{201c}{}\u{201d}?",
            self.request.name
        );
        let answer = modal::ask(
            window,
            cx,
            if replace {
                PromptLevel::Critical
            } else {
                PromptLevel::Warning
            },
            &message,
            Some(&confirm_detail(replace, self.request.root)),
            &["Cancel", "Change permissions"],
            modal::Extras::default(),
        );
        cx.spawn_in(window, async move |this, cx| {
            let yes = answer.await == Some(1);
            this.update_in(cx, |this, window, cx| {
                if !yes {
                    this.busy = false;
                    cx.notify();
                    return;
                }
                let spec = Spec {
                    work: Work::Permissions {
                        writer: this.request.writer.clone(),
                        node: this.request.node,
                        descriptor: bytes,
                        mode,
                    },
                    dest: PathBuf::from(&this.request.name),
                    total_bytes: None,
                    resource_forks: false,
                    origin: aux_window::main_window(cx),
                    place: Some(this.request.place.clone()),
                };
                this.request
                    .transfers
                    .update(cx, |transfers, cx| transfers.enqueue_spec(spec, cx));
                aux_window::close_window(window, cx);
            })
            .ok();
        })
        .detach();
    }

    // ---- drawing ----

    fn stop(&mut self, stop: Stop, cx: &Context<Self>) -> FocusHandle {
        self.stops
            .entry(stop)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// `element` as a button: a tab stop that Enter, Space and a click press.
    fn pressable(
        &mut self,
        stop: Stop,
        element: Stateful<Div>,
        colors: &Colors,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Stateful<Div> {
        let handle = self.stop(stop, cx);
        let ink = colors.ink3;
        let by_key = act.clone();
        element
            .key_context(BUTTON)
            .track_focus(&handle)
            .cursor_pointer()
            .focus(move |style| crate::theme::keyboard_only(style, |style| style.border_color(ink)))
            .on_action(cx.listener(move |this, _: &controls::Press, window, cx| {
                by_key(this, window, cx);
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    act(this, window, cx);
                }
            }))
    }

    fn button(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        colors: &Colors,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(sizes::CONTROL)
            .px(space::S12)
            .rounded(radius::field())
            .border_1()
            .border_color(transparent_black())
            .bg(colors.field)
            .text_color(colors.ink)
            .whitespace_nowrap()
            .hover(|style| style.opacity(0.85))
            .child(label.into())
    }

    fn quiet(text: impl Into<SharedString>, color: gpui::Hsla) -> Div {
        div()
            .text_size(text::SMALL.size)
            .text_color(color)
            .child(text.into())
    }

    /// A tick box; the tick fades in and out.
    fn tick(
        id: impl Into<ElementId>,
        on: bool,
        enabled: bool,
        colors: &Colors,
        fade: Animation,
    ) -> Stateful<Div> {
        let color = if enabled { colors.ink } else { colors.ink3 };
        let mark = svg()
            .path(Icon::Check.path())
            .size(metrics::PERMISSION_TICK)
            .text_color(color);
        let mark: AnyElement = mark
            .with_animation(("tick", usize::from(on)), fade, move |mark, t| {
                mark.opacity(if on { t } else { 0.0 })
            })
            .into_any_element();
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(metrics::PERMISSION_BOX)
            .rounded(radius::mark())
            .border_1()
            .border_color(colors.line)
            .when(enabled, |tick| tick.bg(colors.field))
            .child(mark)
    }

    fn render_rows(
        &mut self,
        entries: &[Entry],
        accounts: &HashMap<String, String>,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Div {
        let mut list = div().flex().flex_col();
        for (index, entry) in entries.iter().enumerate() {
            let chosen = index == self.selected;
            let (ink, soft) = if chosen {
                (colors.on_mark, colors.on_mark)
            } else if entry.inherited {
                (colors.ink3, colors.ink3)
            } else {
                (colors.ink, colors.ink3)
            };
            // One account often has two inherited entries, told apart by where they apply.
            let note: SharedString = match (entry.inherited, self.request.folder) {
                (false, _) => entry.applies_to().into(),
                (true, false) => "Inherited".into(),
                (true, true) => format!("Inherited \u{b7} {}", entry.applies_to()).into(),
            };
            let row = div()
                .id(("permissions-row", index))
                .flex()
                .flex_col()
                .px(space::S8)
                .py(space::S4)
                .rounded(radius::row())
                .border_1()
                .border_color(transparent_black())
                .when(chosen, |row| row.bg(colors.mark))
                .when(!chosen, |row| row.hover(|style| style.bg(colors.hover)))
                .text_color(ink)
                .child(
                    div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(name_of(&entry.sid, accounts)),
                )
                .child(Self::quiet(note, soft));
            list = list.child(self.pressable(
                Stop::Row(index),
                row,
                colors,
                cx,
                move |this, _, cx| {
                    this.selected = index;
                    cx.notify();
                },
            ));
        }
        list
    }

    /// The boxes of the selected row.
    fn render_boxes(&mut self, entry: &Entry, colors: &Colors, cx: &Context<Self>) -> Div {
        let editable = entry.editable() && !self.busy;
        let fade = motion::timing_for(motion::QUICK, motion::reduced(cx)).animation();
        let column = |text: &'static str| {
            div()
                .flex()
                .flex_none()
                .justify_center()
                .w(metrics::PERMISSION_COLUMN)
                .text_size(text::SMALL.size)
                .text_color(colors.ink3)
                .child(text)
        };
        let mut table = div().flex().flex_col().gap(space::S4).child(
            div()
                .flex()
                .flex_row()
                .child(div().flex_1().min_w_0())
                .child(column("Allow"))
                .child(column("Deny")),
        );
        for (line, right) in Right::ALL.into_iter().enumerate() {
            let mut row = div()
                .flex()
                .flex_row()
                .items_center()
                .child(div().flex_1().min_w_0().child(right.label()));
            for (allow, mask) in [(true, entry.allow), (false, entry.deny)] {
                let id = ("permissions-box", line * 2 + usize::from(!allow));
                let mut tick = Self::tick(id, right.ticked(mask), editable, colors, fade.clone());
                if editable {
                    let index = self.selected;
                    tick = self.pressable(
                        Stop::Box(allow, right),
                        tick,
                        colors,
                        cx,
                        move |this, _, cx| this.edit(cx, |draft| draft.click(index, allow, right)),
                    );
                }
                row = row.child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_center()
                        .w(metrics::PERMISSION_COLUMN)
                        .child(tick),
                );
            }
            table = table.child(row);
        }
        if entry.inherited {
            table = table.child(Self::quiet(
                "Comes from a folder above. Stop inheriting to change it.",
                colors.ink3,
            ));
        } else {
            if !entry.editable() {
                table = table.child(Self::quiet(
                    "Holds special permissions the boxes cannot show. It can only be removed.",
                    colors.ink3,
                ));
            }
            let index = self.selected;
            let remove = Self::button("permissions-remove", "Remove", colors);
            let remove = self.pressable(Stop::Remove, remove, colors, cx, move |this, _, cx| {
                this.edit(cx, |draft| draft.remove(index));
                this.selected = index.saturating_sub(1);
            });
            table = table.child(div().flex().flex_row().child(remove));
        }
        table
    }

    /// The account field with Add and "Make owner", and the common accounts.
    fn render_account(&mut self, colors: &Colors, window: &Window, cx: &mut Context<Self>) -> Div {
        let handle = self.stop(Stop::Field, cx);
        let reduced = motion::reduced(cx);
        let field = if handle.is_focused(window) {
            rename_text(
                "permissions-account-text",
                &self.account,
                colors,
                reduced,
                false,
                true,
                Some(std::rc::Rc::new(cx.listener(
                    |this: &mut Self,
                     pointer: &crate::components::text_line::FieldPointer,
                     _,
                     cx| {
                        pointer.apply(&mut this.account);
                        cx.notify();
                    },
                ))),
            )
            .flex_1()
            .min_w_0()
            .into_any_element()
        } else {
            let (shown, color) = if self.account.text().is_empty() {
                ("Account name or SID".into(), colors.ink3)
            } else {
                (
                    SharedString::from(self.account.text().to_owned()),
                    colors.ink,
                )
            };
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .px(space::S8)
                .h(sizes::CONTROL)
                .flex()
                .items_center()
                .rounded(radius::field())
                .bg(colors.field)
                .text_color(color)
                .child(shown)
                .into_any_element()
        };
        let input = div()
            .id("permissions-account")
            .key_context(RENAMING)
            .track_focus(&handle)
            .flex()
            .flex_1()
            .min_w_0()
            .cursor_text()
            .on_action(cx.listener(|this, _: &host_ops::EditLeft, _, cx| {
                this.account.left(false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditRight, _, cx| {
                this.account.right(false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditSelectLeft, _, cx| {
                this.account.left(true);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditSelectRight, _, cx| {
                this.account.right(true);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditHome, _, cx| {
                this.account.home(false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditEnd, _, cx| {
                this.account.end(false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditBackspace, _, cx| {
                this.account.backspace();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditDelete, _, cx| {
                this.account.delete();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditSelectAll, _, cx| {
                this.account.select_all();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditCommit, _, cx| {
                this.take_account(false, cx);
            }))
            .on_action(cx.listener(|this, _: &host_ops::EditCancel, _, cx| {
                this.account = RenameEdit::new("");
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.account_key(event, cx);
            }))
            .child(field);
        let input = crate::components::rename_text::word_actions(input, cx, |this: &mut Self| {
            Some(&mut this.account)
        });
        let add = Self::button("permissions-add", "Add", colors);
        let add = self.pressable(Stop::Add, add, colors, cx, |this, _, cx| {
            this.take_account(false, cx);
        });
        let own = Self::button("permissions-make-owner", "Make owner", colors);
        let own = self.pressable(Stop::MakeOwner, own, colors, cx, |this, _, cx| {
            this.take_account(true, cx);
        });
        let mut common = div().flex().flex_row().flex_wrap().gap(space::S4);
        for (at, text) in COMMON.into_iter().enumerate() {
            let Some(sid) = Sid::parse_str(text) else {
                continue;
            };
            let full = sid.well_known_name().unwrap_or(text);
            let short = full.rsplit('\\').next().unwrap_or(full);
            let chip = Self::button(("permissions-common", at), short.to_owned(), colors);
            common = common.child(self.pressable(
                Stop::Common(at),
                chip,
                colors,
                cx,
                move |this, _, cx| this.use_principal(sid.clone(), None, false, cx),
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(space::S8)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(space::S8)
                    .child(input)
                    .child(add)
                    .child(own),
            )
            .child(common)
    }

    fn render_inheritance(
        &mut self,
        inherits: bool,
        can_enable: bool,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> Div {
        let choices: &[(u8, &'static str, Inheritance)] = if inherits {
            &[
                (0, "Stop, keep a copy", Inheritance::KeepAsOwn),
                (1, "Stop and remove", Inheritance::Remove),
            ]
        } else if can_enable {
            &[(2, "Inherit again", Inheritance::Enable)]
        } else {
            &[]
        };
        let mut buttons = div().flex().flex_row().flex_wrap().gap(space::S8);
        for &(id, label, change) in choices {
            let button = Self::button(("permissions-inherit", usize::from(id)), label, colors);
            buttons = buttons.child(self.pressable(
                Stop::Inherit(id),
                button,
                colors,
                cx,
                move |this, _, cx| {
                    this.edit(cx, |draft| draft.set_inheritance(change));
                    this.selected = 0;
                },
            ));
        }
        let said = if inherits {
            "Takes permissions from the folder above."
        } else {
            "Does not take permissions from the folder above."
        };
        div()
            .flex()
            .flex_col()
            .gap(space::S8)
            .child(Self::quiet(said, colors.ink2))
            .child(buttons)
    }

    fn render_body(&mut self, colors: &Colors, window: &Window, cx: &mut Context<Self>) -> Div {
        let Phase::Ready(loaded) = &self.phase else {
            let said = match &self.phase {
                Phase::Failed(reason) => Self::quiet(reason.clone(), colors.ink2),
                _ => Self::quiet("Reading\u{2026}", colors.ink3),
            };
            return div().child(said);
        };
        let draft = &loaded.draft;
        let entries = draft.entries();
        let accounts = loaded.accounts.clone();
        let owner = draft
            .owner()
            .map_or_else(|| "Unknown".into(), |sid| name_of(sid, &accounts));
        let (inherits, can_enable) = (draft.inherits(), draft.can_enable());
        let (folder, replace, open) = (draft.folder(), draft.replace(), draft.open_to_everyone());
        let unordered = draft.unordered();
        self.selected = self.selected.min(entries.len().saturating_sub(1));

        let mut body = div()
            .flex()
            .flex_col()
            .gap(space::S16)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(space::S8)
                    .child(div().flex_none().text_color(colors.ink3).child("Owner"))
                    .child(div().flex_1().min_w_0().child(owner)),
            )
            .child(self.render_account(colors, window, cx));
        if open {
            body = body.child(Self::quiet(
                "There is no access list: everyone has full access. Adding an account makes a \
                 list, and only what is on it is allowed.",
                colors.ink2,
            ));
        }
        if unordered {
            body = body.child(Self::quiet(
                "This list is not in Windows' usual order. Changing it sorts it, denies first, \
                 which can change who gets in.",
                colors.ink2,
            ));
        }
        body = body.child(self.render_rows(&entries, &accounts, colors, cx));
        if let Some(entry) = entries.get(self.selected) {
            body = body.child(self.render_boxes(entry, colors, cx));
        }
        // A volume's top folder has no folder above to take anything from.
        if !self.request.root {
            body = body.child(self.render_inheritance(inherits, can_enable, colors, cx));
        }
        if folder {
            let fade = motion::timing_for(motion::QUICK, motion::reduced(cx)).animation();
            let tick = Self::tick("permissions-replace-box", replace, true, colors, fade);
            let line = div()
                .id("permissions-replace")
                .flex()
                .flex_row()
                .items_center()
                .gap(space::S8)
                .rounded(radius::row())
                .border_1()
                .border_color(transparent_black())
                .child(tick)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child("Replace the permissions of everything inside"),
                );
            body =
                body.child(
                    self.pressable(Stop::Replace, line, colors, cx, move |this, _, cx| {
                        this.edit(cx, |draft| draft.set_replace(!replace))
                    }),
                );
        }
        body
    }

    fn render_footer(&mut self, colors: &Colors, cx: &Context<Self>) -> Div {
        let (can_apply, problem) = match &self.phase {
            Phase::Ready(loaded) => (
                !self.busy && loaded.draft.changed() && loaded.draft.problem().is_none(),
                loaded.draft.problem(),
            ),
            _ => (false, None),
        };
        let said = self
            .error
            .clone()
            .or_else(|| problem.map(SharedString::from));
        let cancel = Self::button("permissions-cancel", "Cancel", colors);
        let cancel = self.pressable(Stop::Cancel, cancel, colors, cx, |_, window, cx| {
            aux_window::close_window(window, cx);
        });
        let apply = Self::button("permissions-apply", "Apply", colors)
            .when(!can_apply, |apply| apply.text_color(colors.ink3));
        let apply = self.pressable(Stop::Apply, apply, colors, cx, |this, window, cx| {
            this.apply(window, cx);
        });
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(space::S8)
            .p(space::S16)
            .border_t_1()
            .border_color(colors.line)
            .children(said.map(|said| Self::quiet(said, colors.log_error)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(space::S8)
                    .child(cancel)
                    .child(apply),
            )
    }
}

impl Focusable for PermissionsEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PermissionsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let fade = motion::timing_for(motion::STANDARD, motion::reduced(cx)).animation();
        let ready = matches!(self.phase, Phase::Ready(_));
        let body = self.render_body(&colors, window, cx).with_animation(
            ("permissions-body", usize::from(ready)),
            fade,
            |body, t| body.opacity(t),
        );
        let footer = self.render_footer(&colors, cx);
        div()
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &workspace::FocusNext, window, _| window.focus_next()))
            .on_action(cx.listener(|_, _: &workspace::FocusPrev, window, _| window.focus_prev()))
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.sheet)
            .text_color(colors.ink)
            .font(fonts::ui_font())
            .text_size(text::BODY.size)
            .child(
                div()
                    .id("permissions-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .p(space::S16)
                    .child(body),
            )
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_confirmation_names_the_bin_only_for_replace_on_the_top_folder() {
        assert!(confirm_detail(true, true).contains("Recycle Bin"));
        assert!(!confirm_detail(true, false).contains("Recycle Bin"));
        assert!(!confirm_detail(false, true).contains("Recycle Bin"));
        assert!(confirm_detail(false, false).ends_with("cannot be undone."));
    }
}
