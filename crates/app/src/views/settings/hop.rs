// Disk Atlas: a fast, cross-platform file explorer with native filesystem support.
// Copyright (C) 2026 Julian
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! The Hop page of Settings (Y5 H3): this device's name and download folder, the paired devices,
//! the firewall rule, unfinished transfers and the history. The switch for who may reach this
//! device is an ordinary row of the table; everything here is what a row cannot say.

use atlas_hop::tls::Fingerprint;
use chrono::{DateTime, Local};
use gpui::{Context, Div, FocusHandle, ParentElement, Subscription, Window, div, prelude::*};

use super::{EditKey, ROW_HEIGHT, SettingsView, edit_key, sizes};
use crate::state::hop::{Hop, Status};
use crate::state::hop_job::{Direction, HistoryEntry};
use crate::state::rename::{Limit, RenameEdit, Rules};
use crate::state::settings::Settings;
use crate::theme::{
    Colors,
    scale::{space, text},
};

/// The most characters of a device name.
const MAX_NAME: usize = 48;

/// The newest history lines the page shows.
const HISTORY_SHOWN: usize = 8;

/// What is being typed: this device's own name, or a paired device's.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Name,
    Device(Fingerprint),
}

/// The words the page matches a search against.
const WORDS: &str = "hop send receive nearby paired device pair firewall network name download folder \
                     discard unfinished transfer history airdrop";

/// `true` when the page answers `query`.
pub(super) fn matches(query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || query.split_whitespace().all(|word| WORDS.contains(word))
}

/// The buttons and the text being typed on the page.
pub(super) struct HopPage {
    /// The name being typed and what it is the name of.
    pub(super) edit: Option<(Target, RenameEdit)>,
    /// Name, Choose folder, Reset folder, Firewall, Discard, Clear history.
    focus: [FocusHandle; 6],
    /// Rename, Always accept and Forget of each paired device, made as devices appear.
    devices: Vec<[FocusHandle; 3]>,
    /// Redraws the page when Hop's own state changes (devices, history, unfinished transfers).
    _watch: Option<Subscription>,
}

impl HopPage {
    pub(super) fn new(cx: &mut Context<SettingsView>) -> Self {
        Self {
            edit: None,
            focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            devices: Vec::new(),
            _watch: Hop::shared(cx).map(|hop| cx.observe(&hop, |_, _, cx| cx.notify())),
        }
    }
}

/// "12 Jan 2026, 09:41" for Unix milliseconds, in the computer's local time.
fn when(at_ms: i64) -> String {
    DateTime::from_timestamp_millis(at_ms)
        .map(|utc| {
            utc.with_timezone(&Local)
                .format("%-d %b %Y, %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// One history line: "Sent 3 files (4.2 MB) to Kitchen laptop".
fn history_line(entry: &HistoryEntry) -> String {
    let what = match entry.files {
        0 => String::new(),
        1 => " 1 file".to_owned(),
        n => format!(" {} files", crate::format::grouped(n)),
    };
    let size = if entry.bytes == 0 {
        String::new()
    } else {
        format!(" ({})", crate::format::size(entry.bytes))
    };
    let preposition = match entry.direction {
        Direction::Send => "to",
        Direction::Receive => "from",
    };
    format!(
        "{}{what}{size} {preposition} {}",
        entry.result.label(entry.direction),
        entry.device
    )
}

impl SettingsView {
    /// The Hop page was opened: look for transfers that were cut and never resumed.
    pub(super) fn hop_opened(&self, cx: &mut Context<Self>) {
        if let Some(hop) = Hop::shared(cx) {
            hop.update(cx, |hop, cx| hop.refresh_unfinished(cx));
        }
    }

    /// Starts typing `target`'s name; every key goes to it until Enter or Escape.
    fn start_hop_edit(
        &mut self,
        target: Target,
        current: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_recording();
        let mut edit = RenameEdit::new("");
        edit.insert(current);
        edit.select_all();
        self.hop.edit = Some((target, edit));
        let view = cx.entity().downgrade();
        let handle = window.window_handle();
        self.recorder = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            cx.stop_propagation();
            let keystroke = event.keystroke.clone();
            view.update(cx, |this, cx| this.hop_key(keystroke, cx)).ok();
        }));
        cx.notify();
    }

    /// One key while a Hop name is being typed.
    fn hop_key(&mut self, keystroke: gpui::Keystroke, cx: &mut Context<Self>) {
        let Some((target, edit)) = &mut self.hop.edit else {
            return;
        };
        let target = *target;
        match edit_key(edit, &keystroke, Rules::text(Limit::Chars(MAX_NAME)), cx) {
            EditKey::Escape => self.stop_recording(),
            EditKey::Enter => {
                let typed = edit.text().to_owned();
                self.stop_recording();
                match target {
                    Target::Name => Hop::set_name(Some(&typed), cx),
                    Target::Device(fingerprint) => {
                        if let Some(hop) = Hop::shared(cx) {
                            hop.update(cx, |hop, cx| hop.rename_device(&fingerprint, &typed, cx));
                        }
                    }
                }
            }
            EditKey::Typing => {}
        }
        cx.notify();
    }

    /// The text of the name being typed with a cursor, when `target` is the one being typed.
    fn hop_typing(&self, target: Target) -> Option<String> {
        self.hop
            .edit
            .as_ref()
            .filter(|(typing, _)| *typing == target)
            .map(|(_, edit)| {
                let at = edit.selection().end.min(edit.text().len());
                let (before, after) = edit.text().split_at(at);
                format!("{before}\u{2502}{after}")
            })
    }

    /// A line of the page: `name` and a note under it on the left, the buttons on the right.
    fn hop_line(
        colors: Colors,
        name: impl Into<gpui::SharedString>,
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

    fn hop_side() -> Div {
        div().flex().flex_row().items_center().gap(space::S8)
    }

    /// A quiet button: no fill, the small grey text of a row's second action.
    fn hop_quiet(button: gpui::Stateful<Div>, colors: Colors) -> gpui::Stateful<Div> {
        button
            .h(sizes::CONTROL_SEGMENT)
            .bg(gpui::transparent_black())
            .border_color(gpui::transparent_black())
            .text_size(text::SMALL.size)
            .text_color(colors.ink2)
    }

    pub(super) fn render_hop(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        if !matches(&self.query) {
            return div();
        }
        let Some(hop) = Hop::shared(cx) else {
            return div();
        };
        let (status, trusted, unfinished, public, history) = {
            let hop = hop.read(cx);
            (
                hop.status(),
                hop.trusted().to_vec(),
                hop.unfinished().len(),
                hop.public_network(),
                hop.history(),
            )
        };
        let mut page = div().flex().flex_col().mt(space::S24);

        // This device -------------------------------------------------------------------------
        let name_now = Hop::name(cx);
        let custom_name = Settings::get(cx)
            .text_of("hop.name")
            .is_some_and(|name| !name.trim().is_empty());
        let typing = self.hop_typing(Target::Name);
        let name_button = Self::text_button(
            "settings-hop-name",
            typing.clone().unwrap_or_else(|| name_now.clone()),
            &self.hop.focus[0],
            colors,
            true,
            typing.is_some(),
        );
        let name_button = Self::pressable(name_button, cx, |this, window, cx| {
            if this.hop.edit.is_some() {
                this.stop_recording();
                cx.notify();
            } else {
                let current = Hop::name(cx);
                this.start_hop_edit(Target::Name, &current, window, cx);
            }
        });
        let mut name_side = Self::hop_side().child(name_button);
        if custom_name && typing.is_none() {
            let reset = Self::hop_quiet(
                Self::text_button(
                    "settings-hop-name-reset",
                    "Reset",
                    &self.hop.focus[1],
                    colors,
                    true,
                    false,
                ),
                colors,
            );
            name_side = name_side.child(Self::pressable(reset, cx, |this, _, cx| {
                this.stop_recording();
                Hop::set_name(None, cx);
            }));
        }
        let mut here = Self::card(colors).child(Self::hop_line(
            colors,
            "Name",
            Some("What other devices see when they look for this one".to_owned()),
            name_side,
            true,
        ));

        let folder = Hop::dest(cx);
        let custom_folder = Settings::get(cx)
            .text_of("hop.dest")
            .is_some_and(|dest| !dest.trim().is_empty());
        let choose = Self::pressable(
            Self::text_button(
                "settings-hop-folder",
                "Choose folder\u{2026}",
                &self.hop.focus[2],
                colors,
                true,
                false,
            ),
            cx,
            |_, _, cx| {
                let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: None,
                });
                cx.spawn(async move |_, cx| {
                    if let Ok(Ok(Some(paths))) = chosen.await
                        && let Some(path) = paths.into_iter().next()
                    {
                        cx.update(|cx| Hop::set_dest(Some(&path), cx)).ok();
                    }
                })
                .detach();
            },
        );
        let mut folder_side = Self::hop_side().child(choose);
        if custom_folder {
            let reset = Self::hop_quiet(
                Self::text_button(
                    "settings-hop-folder-reset",
                    "Reset",
                    &self.hop.focus[3],
                    colors,
                    true,
                    false,
                ),
                colors,
            );
            folder_side = folder_side.child(Self::pressable(reset, cx, |_, _, cx| {
                Hop::set_dest(None, cx);
            }));
        }
        here = here.child(Self::hop_line(
            colors,
            "Received files go to",
            Some(folder.display().to_string()),
            folder_side,
            false,
        ));

        if cfg!(windows) {
            let allow = Self::pressable(
                Self::text_button(
                    "settings-hop-firewall",
                    "Allow Hop\u{2026}",
                    &self.hop.focus[4],
                    colors,
                    true,
                    false,
                ),
                cx,
                |_, _, cx| {
                    if let Some(hop) = Hop::shared(cx) {
                        hop.update(cx, |hop, cx| hop.allow_through_firewall(cx));
                    }
                },
            );
            here = here.child(Self::hop_line(
                colors,
                "Windows Firewall",
                Some(
                    "Other devices reach this one through a rule for Disk Atlas on private networks. An install for all users makes it; for just you, Windows asks once."
                        .to_owned(),
                ),
                Self::hop_side().child(allow),
                false,
            ));
        }
        if public {
            here = here.child(Self::hop_line(
                colors,
                "This network is Public",
                Some(
                    "Windows calls it Public, so other devices cannot reach this one. Mark it Private in Windows network settings."
                        .to_owned(),
                ),
                Self::hop_side(),
                false,
            ));
        }
        if let Status::Failed(why) = &status {
            here = here.child(Self::hop_line(
                colors,
                "Hop could not start",
                Some(why.clone()),
                Self::hop_side(),
                false,
            ));
        }
        page = page
            .child(Self::group_head("This device", true, colors))
            .child(here);

        // Paired devices ----------------------------------------------------------------------
        while self.hop.devices.len() < trusted.len() {
            self.hop
                .devices
                .push(std::array::from_fn(|_| cx.focus_handle().tab_stop(true)));
        }
        let mut paired = Self::card(colors);
        if trusted.is_empty() {
            paired = paired.child(Self::hop_line(
                colors,
                "No paired devices",
                Some("Open Disk Atlas on the other device and choose Pair a new device in the sidebar's Nearby section.".to_owned()),
                Self::hop_side(),
                true,
            ));
        }
        for (at, device) in trusted.iter().enumerate() {
            let fingerprint = device.fingerprint;
            let typing = self.hop_typing(Target::Device(fingerprint));
            let [rename_focus, accept_focus, forget_focus] = self.hop.devices[at].clone();
            let rename = Self::text_button(
                ("settings-hop-device", at),
                typing.clone().unwrap_or_else(|| device.name.clone()),
                &rename_focus,
                colors,
                true,
                typing.is_some(),
            );
            let rename = Self::pressable(rename, cx, move |this, window, cx| {
                if this.hop.edit.is_some() {
                    this.stop_recording();
                    cx.notify();
                } else {
                    let current = Hop::shared(cx)
                        .and_then(|hop| {
                            hop.read(cx)
                                .trusted()
                                .iter()
                                .find(|device| device.fingerprint == fingerprint)
                                .map(|device| device.name.clone())
                        })
                        .unwrap_or_default();
                    this.start_hop_edit(Target::Device(fingerprint), &current, window, cx);
                }
            });
            let always = device.always_accept;
            let accept = Self::hop_quiet(
                Self::text_button(
                    ("settings-hop-accept", at),
                    if always {
                        "Always accept: on"
                    } else {
                        "Always accept: off"
                    },
                    &accept_focus,
                    colors,
                    true,
                    false,
                ),
                colors,
            );
            let accept = Self::pressable(accept, cx, move |_, _, cx| {
                if let Some(hop) = Hop::shared(cx) {
                    hop.update(cx, |hop, cx| {
                        hop.set_always_accept(&fingerprint, !always, cx)
                    });
                }
            });
            let forget = Self::hop_quiet(
                Self::text_button(
                    ("settings-hop-forget", at),
                    "Forget",
                    &forget_focus,
                    colors,
                    true,
                    false,
                ),
                colors,
            );
            let forget = Self::pressable(forget, cx, move |_, _, cx| {
                if let Some(hop) = Hop::shared(cx) {
                    hop.update(cx, |hop, cx| hop.forget(&fingerprint, cx));
                }
            });
            let note = if always {
                "Receives from it without asking"
            } else {
                "Asks before receiving from it"
            };
            paired = paired.child(Self::hop_line(
                colors,
                format!("Paired {}", when(device.paired_ms)),
                Some(note.to_owned()),
                Self::hop_side().child(rename).child(accept).child(forget),
                at == 0,
            ));
        }
        page = page
            .child(Self::group_head("Paired devices", false, colors))
            .child(paired);

        // Unfinished transfers ----------------------------------------------------------------
        if unfinished > 0 {
            let discard = Self::pressable(
                Self::text_button(
                    "settings-hop-discard",
                    "Discard\u{2026}",
                    &self.hop.focus[5],
                    colors,
                    true,
                    false,
                ),
                cx,
                |_, _, cx| {
                    if let Some(hop) = Hop::shared(cx) {
                        hop.update(cx, |hop, cx| hop.confirm_discard(cx));
                    }
                },
            );
            let what = if unfinished == 1 {
                "1 unfinished transfer".to_owned()
            } else {
                format!("{unfinished} unfinished transfers")
            };
            page = page
                .child(Self::group_head("Cut transfers", false, colors))
                .child(Self::card(colors).child(Self::hop_line(
                    colors,
                    what,
                    Some("Send the same files again from the other device to pick up where they stopped, or discard what they left.".to_owned()),
                    Self::hop_side().child(discard),
                    true,
                )));
        }

        // History -----------------------------------------------------------------------------
        if !history.is_empty() {
            let mut recent = Self::card(colors);
            for (at, entry) in history.iter().rev().take(HISTORY_SHOWN).enumerate() {
                recent = recent.child(Self::hop_line(
                    colors,
                    history_line(entry),
                    Some(when(entry.at_ms)),
                    Self::hop_side(),
                    at == 0,
                ));
            }
            let clear = Self::hop_quiet(
                Self::text_button(
                    "settings-hop-clear",
                    "Clear history",
                    &self.hop.focus[5],
                    colors,
                    true,
                    false,
                ),
                colors,
            );
            let clear = Self::pressable(clear, cx, |_, _, cx| {
                if let Some(hop) = Hop::shared(cx) {
                    hop.update(cx, |hop, cx| hop.clear_history(cx));
                }
            });
            page = page
                .child(Self::group_head("Recent transfers", false, colors))
                .child(recent)
                .child(
                    div()
                        .mt(space::S8)
                        .flex()
                        .flex_row()
                        .justify_end()
                        .child(clear),
                );
        }
        page
    }
}
