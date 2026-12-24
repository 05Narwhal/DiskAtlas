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

//! The "Encrypted files (EFS)" card of the Disks page (Y5 N2d): the certificates Disk Atlas has
//! been given to read files that Windows encrypted (NTFS EFS), a button to add a certificate
//! file (`.pfx`, with its password typed here as dots and never saved), and, on Windows, a
//! button to use the user's own certificate store. Keys last until Disk Atlas closes.

use gpui::{
    Context, Div, FocusHandle, ParentElement, PathPromptOptions, SharedString, Subscription, div,
    prelude::*,
};

use super::{EditKey, ROW_HEIGHT, SettingsView, edit_key, sizes};
use crate::components::rename_text::field_line;
use crate::state::efs_keys::{self, Import, KeysChanged};
use crate::state::rename::{Limit, RenameEdit, Rules};
use crate::theme::{
    Colors,
    scale::{radius, space, text},
};

/// The most characters of a certificate file's password.
const MAX_PASSWORD: usize = 128;

/// The most remove buttons the card has focus handles for (more certificates still list).
const MAX_ROWS: usize = 8;

/// The words the card matches a search against.
const WORDS: &str = "encrypted files efs certificate pfx key keys windows certificates password \
                     ntfs encrypting file system decrypt";

/// `true` when the card answers `query`.
pub(super) fn matches(query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || query.split_whitespace().all(|word| WORDS.contains(word))
}

/// A certificate file being added: its bytes and the password as typed so far.
struct Adding {
    import: Import,
    password: RenameEdit,
    /// The file is being opened (key derivation is slow by design): no typing meanwhile.
    trying: bool,
}

/// What the card holds.
pub(super) struct EfsPage {
    adding: Option<Adding>,
    /// Why the last try failed, shown under the file's name.
    failure: Option<SharedString>,
    /// Add file, Use Windows certificates, the password, Cancel, Add.
    focus: [FocusHandle; 5],
    removes: Vec<FocusHandle>,
    _watch: Subscription,
}

impl EfsPage {
    pub(super) fn new(cx: &mut Context<SettingsView>) -> Self {
        Self {
            adding: None,
            failure: None,
            focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            removes: (0..MAX_ROWS)
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            _watch: cx.observe_global::<KeysChanged>(|_, cx| cx.notify()),
        }
    }

    /// Forgets a certificate file that was being added.
    pub(super) fn cancel(&mut self) {
        self.adding = None;
        self.failure = None;
    }
}

impl SettingsView {
    /// "Add certificate file\u{2026}": the system's file prompt, then the password.
    fn efs_choose(&mut self, cx: &mut Context<Self>) {
        // Debug builds: DISK_ATLAS_EFS_PFX=<path> stands in for the file prompt (a screenshot run
        // cannot drive the system's dialog). The password is still typed.
        let forced = if cfg!(debug_assertions) {
            std::env::var_os("DISK_ATLAS_EFS_PFX").map(std::path::PathBuf::from)
        } else {
            None
        };
        tracing::debug!(stood_in = forced.is_some(), "EFS: add certificate file");
        let chosen = forced.is_none().then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: None,
            })
        });
        cx.spawn(async move |this, cx| {
            let path = match (forced, chosen) {
                (Some(path), _) => path,
                (None, Some(chosen)) => {
                    let Ok(Ok(Some(paths))) = chosen.await else {
                        return;
                    };
                    let Some(path) = paths.into_iter().next() else {
                        return;
                    };
                    path
                }
                (None, None) => return,
            };
            this.update(cx, |this, cx| match Import::read(&path) {
                Ok(import) => {
                    // Listening first: it ends every other edit, which also forgets a file being
                    // added, so the new one is set after it.
                    this.efs_listen(cx);
                    this.efs.failure = None;
                    this.efs.adding = Some(Adding {
                        import,
                        password: RenameEdit::new(""),
                        trying: false,
                    });
                    cx.notify();
                }
                Err(reason) => {
                    this.efs.failure = Some(reason);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Every key goes to the password until Enter or Escape.
    fn efs_listen(&mut self, cx: &mut Context<Self>) {
        self.stop_recording();
        let view = cx.entity().downgrade();
        self.recorder = Some(cx.intercept_keystrokes(move |event, _, cx| {
            cx.stop_propagation();
            let keystroke = event.keystroke.clone();
            view.update(cx, |this, cx| this.efs_key(&keystroke, cx))
                .ok();
        }));
    }

    fn efs_key(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) {
        let Some(adding) = &mut self.efs.adding else {
            return;
        };
        if adding.trying {
            return;
        }
        let rules = Rules::secret(Limit::Chars(MAX_PASSWORD));
        match edit_key(&mut adding.password, keystroke, rules, cx) {
            EditKey::Escape => {
                self.efs.cancel();
                self.stop_recording();
            }
            EditKey::Enter => self.efs_try(cx),
            EditKey::Typing => {}
        }
        cx.notify();
    }

    /// Opens the certificate file with the typed password on a background thread.
    fn efs_try(&mut self, cx: &mut Context<Self>) {
        let Some(adding) = &mut self.efs.adding else {
            return;
        };
        if adding.trying {
            return;
        }
        adding.import.set_password(adding.password.text());
        adding.password = RenameEdit::new("");
        adding.trying = true;
        self.efs.failure = None;
        let (label, data, password) = adding.import.take_for_try();
        let task = cx
            .background_executor()
            .spawn(async move { efs_keys::add_pfx(&label, &data, password) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        this.efs.cancel();
                        this.stop_recording();
                        KeysChanged::announce(cx);
                    }
                    Err(disk_atlas_lib::error::Error::WrongPassword) => {
                        // The file stays chosen: type again.
                        if let Some(adding) = &mut this.efs.adding {
                            adding.trying = false;
                        }
                        this.efs.failure = Some(efs_keys::import_failure(
                            &disk_atlas_lib::error::Error::WrongPassword,
                        ));
                    }
                    Err(error) => {
                        this.efs.cancel();
                        this.stop_recording();
                        this.efs.failure = Some(efs_keys::import_failure(&error));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_efs(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        let sources = efs_keys::sources();
        let has_store = sources
            .iter()
            .any(|s| s.kind == disk_atlas_lib::fs::efs::SourceKind::WindowsStore);
        let mut card = Self::card(colors);

        // The head: what this is and how long keys last.
        card = card.child(Self::efs_line(
            colors,
            "Encrypted files (EFS)",
            Some(
                "Certificates that open files Windows encrypted. They are kept only until \
                 Disk Atlas closes, and a certificate file\u{2019}s password is never saved."
                    .to_owned(),
            ),
            div(),
            true,
        ));

        for (row, source) in sources.iter().enumerate() {
            let (name, note) = efs_keys::describe_source(source);
            let id = source.id;
            let mut side = Self::efs_side();
            if let Some(focus) = self.efs.removes.get(row) {
                let remove = Self::efs_quiet(
                    Self::text_button(
                        ("settings-efs-remove", row),
                        "Remove",
                        focus,
                        colors,
                        true,
                        false,
                    ),
                    colors,
                );
                side = side.child(Self::pressable(remove, cx, move |_, _, cx| {
                    disk_atlas_lib::fs::efs::keyring().remove(id);
                    KeysChanged::announce(cx);
                }));
            }
            card = card.child(Self::efs_line(
                colors,
                name,
                Some(note.to_string()),
                side,
                false,
            ));
        }

        // A certificate file being added: its name, the dots, Add and Cancel.
        if let Some(adding) = &self.efs.adding {
            let label = adding.import.label.clone();
            let trying = adding.trying;
            let placeholder = if trying {
                Some("Opening\u{2026}")
            } else if adding.password.is_empty() {
                Some("Password\u{2026}")
            } else {
                None
            };
            let line = field_line(
                "settings-efs-password-line",
                &adding.password,
                true,
                !trying,
                &colors,
                cx,
                |this: &mut Self| this.efs.adding.as_mut().map(|a| &mut a.password),
            );
            let field = div()
                .id("settings-efs-password")
                .track_focus(&self.efs.focus[2])
                .flex()
                .flex_none()
                .items_center()
                .w(gpui::px(200.))
                .h(sizes::CONTROL)
                .px(space::S8)
                .rounded(radius::field())
                .bg(colors.field)
                .border_1()
                .border_color(colors.line)
                .text_size(text::BODY.size)
                .overflow_hidden()
                .child(match placeholder {
                    Some(words) => div().text_color(colors.ink3).child(words),
                    None => div().flex_1().min_w_0().child(line),
                });
            let add = Self::pressable(
                Self::text_button(
                    "settings-efs-add",
                    "Add",
                    &self.efs.focus[4],
                    colors,
                    !trying,
                    false,
                ),
                cx,
                |this, _, cx| this.efs_try(cx),
            );
            let cancel = Self::pressable(
                Self::efs_quiet(
                    Self::text_button(
                        "settings-efs-cancel",
                        "Cancel",
                        &self.efs.focus[3],
                        colors,
                        true,
                        false,
                    ),
                    colors,
                ),
                cx,
                |this, _, cx| {
                    this.efs.cancel();
                    this.stop_recording();
                    cx.notify();
                },
            );
            let note = self.efs.failure.as_ref().map_or_else(
                || "Type its password and press Enter.".to_owned(),
                ToString::to_string,
            );
            card = card.child(Self::efs_line(
                colors,
                label,
                Some(note),
                Self::efs_side().child(field).child(add).child(cancel),
                false,
            ));
        } else {
            let mut side = Self::efs_side();
            if cfg!(windows) && !has_store {
                side = side.child(Self::pressable(
                    Self::text_button(
                        "settings-efs-store",
                        "Use Windows certificates",
                        &self.efs.focus[1],
                        colors,
                        true,
                        false,
                    ),
                    cx,
                    |this, _, cx| {
                        this.efs.failure = disk_atlas_lib::fs::efs::keyring()
                            .add_windows_store()
                            .err()
                            .map(|error| efs_keys::import_failure(&error));
                        KeysChanged::announce(cx);
                        cx.notify();
                    },
                ));
            }
            side = side.child(Self::pressable(
                Self::text_button(
                    "settings-efs-file",
                    "Add certificate file\u{2026}",
                    &self.efs.focus[0],
                    colors,
                    true,
                    sources.is_empty(),
                ),
                cx,
                |this, _, cx| this.efs_choose(cx),
            ));
            let note = self.efs.failure.as_ref().map_or_else(
                || {
                    if sources.is_empty() {
                        "None added yet. Encrypted files cannot be copied out without one."
                            .to_owned()
                    } else {
                        "Add another certificate for files other people encrypted.".to_owned()
                    }
                },
                ToString::to_string,
            );
            card = card.child(Self::efs_line(
                colors,
                "Certificates",
                Some(note),
                side,
                false,
            ));
        }
        div().mt(space::S12).child(card)
    }

    /// A line of the card: `name` and a note under it on the left, the buttons on the right.
    fn efs_line(
        colors: Colors,
        name: impl Into<SharedString>,
        note: Option<String>,
        side: Div,
        first: bool,
    ) -> Div {
        let mut label = div().flex().flex_col().flex_1().min_w_0().child(
            div()
                .truncate()
                .text_size(text::BODY.size)
                .text_color(colors.ink)
                .child(name.into()),
        );
        if let Some(note) = note {
            label = label.child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink2)
                    .child(note),
            );
        }
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(space::S12)
            .min_h(ROW_HEIGHT)
            .py(space::S8)
            .when(!first, |line| line.border_t_1().border_color(colors.line))
            .child(label)
            .child(side)
    }

    fn efs_side() -> Div {
        div().flex().flex_row().items_center().gap(space::S8)
    }

    /// A quiet button: no fill, the small grey text of a row's second action.
    fn efs_quiet(button: gpui::Stateful<Div>, colors: Colors) -> gpui::Stateful<Div> {
        button
            .h(sizes::CONTROL_SEGMENT)
            .bg(gpui::transparent_black())
            .border_color(gpui::transparent_black())
            .text_size(text::SMALL.size)
            .text_color(colors.ink2)
    }
}
