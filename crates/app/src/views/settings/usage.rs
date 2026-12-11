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

//! Settings › Storage and cache, "Where your space goes" (Y4 U6, design `y4-app.md` §12.4 items
//! 1 and 3, the bar and the list, and the clean-up squares under it).
//!
//! One combined bar for every volume (used by category, then free), a legend list under it, and a
//! button that opens a bar per volume. The numbers come from [`StorageScan`], which measures when
//! the page first draws and again on "Rescan"; the rows keep what they had while it does.
//! Volumes that counted more than the system says they use are scaled down (see
//! [`Breakdown::scaled`]) and the totals then read "About".

use std::time::Instant;

use disk_atlas_lib::storage::{Breakdown, Category};
use gpui::{
    AnimationExt as _, Context, Div, Hsla, IntoElement, ParentElement, SharedString, Stateful,
    Styled, Subscription, div, prelude::*, px, relative,
};

use super::SettingsView;
use crate::state::storage_scan::{self, RowState, StorageScan, VolumeRow};
use crate::theme::{
    Colors, Glyph, metrics, motion,
    scale::{radius, space, text},
};

/// The settings key of the per-disk bars' state ("on" when open).
const EXPANDED_KEY: &str = "storage.expanded";

/// What the page keeps between frames.
pub(super) struct UsageState {
    /// The page watches the model and asked it to measure.
    watching: Option<Subscription>,
    /// A bar per volume instead of the combined one, once the page has been drawn (the saved
    /// choice is read on the first frame).
    expanded: Option<bool>,
    /// When the per-volume bars were last opened or closed, and how many times: the fade replays.
    toggled: Option<(Instant, u32)>,
    /// Rescan, then Show each volume.
    focus: [gpui::FocusHandle; 2],
    /// The clean-up squares, the review and the category details.
    pub(super) cards: super::cards::Cards,
}

impl UsageState {
    pub(super) fn new(cx: &mut Context<SettingsView>) -> Self {
        Self {
            watching: None,
            expanded: None,
            toggled: None,
            focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            cards: super::cards::Cards::default(),
        }
    }
}

/// The colour of a category. The legend names every one, so colour is never the only cue.
fn color_of(category: Category, colors: &Colors) -> Hsla {
    let glyph = |glyph| colors.bar_tint(glyph);
    match category {
        Category::Apps => glyph(Glyph::Application),
        Category::Documents => glyph(Glyph::Document),
        Category::Pictures => glyph(Glyph::Picture),
        Category::Movies => glyph(Glyph::Movie),
        Category::Music => glyph(Glyph::Audio),
        Category::Archives => glyph(Glyph::Archive),
        Category::DiskImages => glyph(Glyph::DiskImage),
        Category::TempCaches => glyph(Glyph::Code),
        Category::RecycleBins => glyph(Glyph::Model3d),
        Category::DiskAtlas => glyph(Glyph::Folder),
        Category::System => colors.relief.opacity(metrics::STORAGE_SYSTEM_OPACITY),
        Category::Other => glyph(Glyph::Other).opacity(metrics::STORAGE_OTHER_OPACITY),
        Category::Free => colors.water,
    }
}

/// A bar of `breakdown`: one segment per category, widths as shares of the capacity (of the parts
/// when the capacity is unknown), Free last.
fn bar(breakdown: &Breakdown, colors: &Colors) -> Div {
    let whole = if breakdown.capacity > 0 {
        breakdown.capacity
    } else {
        breakdown
            .bytes
            .iter()
            .fold(0u64, |sum, part| sum.saturating_add(*part))
    };
    let mut row = div()
        .flex()
        .flex_row()
        .w_full()
        .h(metrics::STORAGE_BAR_HEIGHT)
        .rounded(metrics::STORAGE_BAR_RADIUS)
        .overflow_hidden()
        .bg(colors.track);
    if whole == 0 {
        return row;
    }
    for category in Category::ALL {
        let bytes = breakdown.of(category);
        if bytes == 0 {
            continue;
        }
        let share = (bytes as f64 / whole as f64).clamp(0.0, 1.0) as f32;
        row = row.child(
            div()
                .h_full()
                .flex_none()
                .w(relative(share))
                .bg(color_of(category, colors)),
        );
    }
    row
}

/// "812 GB of 2 TB", with "About" in front when the split is an estimate.
fn used_of(breakdown: &Breakdown, about: bool) -> String {
    let text = format!(
        "{} of {}",
        crate::format::size(breakdown.used()),
        crate::format::size(breakdown.capacity)
    );
    if about { format!("About {text}") } else { text }
}

fn row_note(row: &VolumeRow) -> Option<String> {
    match row.state {
        RowState::Waiting => Some("Waiting\u{2026}".to_owned()),
        RowState::Scanning { files } => Some(format!("Measuring\u{2026} {files} files")),
        RowState::Cached => Some("Earlier result, measuring again\u{2026}".to_owned()),
        RowState::Unreadable if row.breakdown.is_none() => Some("Cannot be measured".to_owned()),
        RowState::Unreadable => Some("Used and free only".to_owned()),
        RowState::Fresh => row
            .breakdown
            .is_some_and(|b| b.partial)
            .then(|| "Some folders could not be read".to_owned()),
    }
}

impl SettingsView {
    /// The group, drawn at the top of Storage and cache. Starts the measuring the first time.
    pub(super) fn render_space(&mut self, colors: Colors, cx: &mut Context<Self>) -> Div {
        let Some(model) = storage_scan::shared(cx) else {
            return div();
        };
        if self.usage.watching.is_none() {
            self.usage.watching = Some(cx.observe(&model, |_, _, cx| cx.notify()));
            let starter = model.clone();
            cx.spawn(async move |_, cx| {
                starter.update(cx, |scan, cx| scan.start(cx)).ok();
            })
            .detach();
        }
        let (rows, combined, scanning) = {
            let scan: &StorageScan = model.read(cx);
            (scan.rows().to_vec(), scan.combined(), scan.scanning())
        };
        let about = combined.partial || rows.iter().any(scaled);
        let timing = motion::timing_for(motion::STANDARD, motion::reduced(cx));
        let expanded = *self.usage.expanded.get_or_insert_with(|| {
            crate::state::settings::Settings::get(cx).text_of(EXPANDED_KEY) == Some("on")
        });

        let rescan = {
            let button = Self::text_button(
                "settings-space-rescan",
                "Rescan",
                &self.usage.focus[0],
                colors,
                !scanning,
                false,
            );
            if scanning {
                button
            } else {
                Self::pressable(button, cx, move |_, _, cx| {
                    if let Some(model) = storage_scan::shared(cx) {
                        model.update(cx, |scan, cx| scan.rescan(cx));
                    }
                })
            }
        };
        let toggle = Self::pressable(
            Self::text_button(
                "settings-space-toggle",
                if expanded {
                    "Show one bar"
                } else {
                    "Show each disk"
                },
                &self.usage.focus[1],
                colors,
                rows.len() > 1,
                false,
            ),
            cx,
            |this, _, cx| {
                let n = this.usage.toggled.map_or(0, |(_, n)| n).wrapping_add(1);
                let open = !this.usage.expanded.unwrap_or(false);
                this.usage.expanded = Some(open);
                this.usage.toggled = Some((Instant::now(), n));
                crate::state::settings::Settings::set(
                    cx,
                    EXPANDED_KEY,
                    crate::state::settings::SettingValue::Text(
                        if open { "on" } else { "off" }.into(),
                    ),
                );
                cx.notify();
            },
        );

        let headline = if combined.capacity == 0 && scanning {
            "Measuring\u{2026}".to_owned()
        } else {
            used_of(&combined, about)
        };
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S12)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(text::BODY.size)
                            .text_color(colors.ink)
                            .child(headline),
                    )
                    .child(
                        div()
                            .text_size(text::SMALL.size)
                            .text_color(colors.ink2)
                            .child(if scanning {
                                "Measuring every disk\u{2026}"
                            } else {
                                "Every disk of this computer and the disks open in Disk Atlas"
                            }),
                    ),
            )
            .child(rescan)
            .child(toggle);

        let recent = self
            .usage
            .toggled
            .filter(|(at, _)| !timing.duration.is_zero() && at.elapsed() < timing.duration);
        let bars = if expanded {
            let mut list = div().flex().flex_col().gap(space::S12);
            for row in &rows {
                list = list.child(Self::volume_bar(row, &colors));
            }
            list
        } else {
            div().child(bar(&combined.scaled(), &colors))
        };
        let bars = match recent {
            Some((_, n)) => bars
                .id(("settings-space-bars", n as usize))
                .with_animation(
                    ("settings-space-fade", n as usize),
                    timing.animation(),
                    |bars, t| bars.opacity(t),
                )
                .into_any_element(),
            None => bars.into_any_element(),
        };

        let mut card = Self::card(colors)
            .py(space::S12)
            .gap(space::S12)
            .child(head)
            .child(bars);
        let shown = combined.scaled();
        let mut parts: Vec<(Category, u64)> = Category::ALL
            .into_iter()
            .filter(|&c| c != Category::Free)
            .map(|c| (c, shown.of(c)))
            .filter(|&(_, bytes)| bytes > 0)
            .collect();
        parts.sort_by_key(|&(_, bytes)| std::cmp::Reverse(bytes));
        let used = shown.used().max(1);
        for (category, bytes) in parts {
            let note = (category == Category::Other && combined.partial)
                .then_some("Includes folders Disk Atlas could not read");
            let open = self.usage.cards.open_detail() == Some(category);
            let id = format!("space-row-{}", category.label());
            let focus = self.usage.cards.focus(&id, cx);
            let row = Self::space_row(category, bytes, used, note, Some((&focus, open)), &colors);
            let row = super::cards::pressing(row, cx, move |this, _, cx| {
                this.toggle_detail(category, cx);
            });
            card = card.child(row);
            if open {
                card = card.child(self.render_detail(category, colors, cx));
            }
        }
        if shown.of(Category::Free) > 0 {
            card = card.child(Self::space_row(
                Category::Free,
                shown.of(Category::Free),
                shown.capacity.max(1),
                None,
                None,
                &colors,
            ));
        }
        div()
            .flex()
            .flex_col()
            .child(Self::group_head("Where your space goes", true, colors))
            .child(card)
            .child(div().h(space::S12))
            .child(self.render_cards(colors, cx))
            .child(div().h(space::S24))
    }

    /// One volume of the expanded view: its name, what it holds and its bar.
    fn volume_bar(row: &VolumeRow, colors: &Colors) -> Div {
        let right = match (&row.breakdown, row_note(row)) {
            (Some(b), _) if b.capacity > 0 => used_of(&b.scaled(), b.over > 0 || b.partial),
            (_, Some(note)) => note,
            _ => String::new(),
        };
        let name = if row.removable {
            format!("{} \u{b7} Removable", row.label)
        } else {
            row.label.to_string()
        };
        let mut block = div()
            .flex()
            .flex_col()
            .gap(space::S4)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .gap(space::S12)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(text::BODY.size)
                            .text_color(colors.ink)
                            .child(SharedString::from(name)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(text::SMALL.size)
                            .text_color(colors.ink2)
                            .child(right),
                    ),
            )
            .child(match &row.breakdown {
                Some(b) => bar(&b.scaled(), colors),
                None => bar(&Breakdown::default(), colors),
            });
        if let Some(note) = row_note(row).filter(|_| row.breakdown.is_some()) {
            block = block.child(
                div()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child(note),
            );
        }
        block
    }

    /// One legend line: swatch, name, size and its share.
    fn space_row(
        category: Category,
        bytes: u64,
        whole: u64,
        note: Option<&'static str>,
        click: Option<(&gpui::FocusHandle, bool)>,
        colors: &Colors,
    ) -> Stateful<Div> {
        let share = (bytes as f64 / whole as f64 * 100.0).clamp(0.0, 100.0);
        let share = if share > 0.0 && share < 1.0 {
            "<1%".to_owned()
        } else {
            format!("{share:.0}%")
        };
        let colors = *colors;
        let colors = &colors;
        div()
            .id(SharedString::from(format!(
                "space-row-{}",
                category.label()
            )))
            .flex()
            .flex_row()
            .items_center()
            .gap(space::S12)
            .min_h(px(36.0))
            .border_t_1()
            .border_color(colors.line)
            .when_some(click, |row, (focus, open)| {
                let line = colors.line;
                let hover = colors.field;
                row.key_context(crate::keymap::BUTTON)
                    .track_focus(focus)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .focus(move |style| {
                        crate::theme::keyboard_only(style, |style| style.border_color(line))
                    })
                    .when(open, |row| row.bg(hover))
            })
            .child(
                div()
                    .flex_none()
                    .size(metrics::STORAGE_CHIP_SWATCH)
                    .rounded(radius::field())
                    .bg(color_of(category, colors)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(text::BODY.size)
                            .text_color(colors.ink)
                            .child(category.label()),
                    )
                    .when_some(note, |col, note| {
                        col.child(
                            div()
                                .text_size(text::SMALL.size)
                                .text_color(colors.ink3)
                                .child(note),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .min_w(px(84.0))
                    .text_right()
                    .text_size(text::BODY.size)
                    .text_color(colors.ink2)
                    .child(crate::format::size(bytes)),
            )
            .child(
                div()
                    .flex_none()
                    .min_w(px(40.0))
                    .text_right()
                    .text_size(text::SMALL.size)
                    .text_color(colors.ink3)
                    .child(share),
            )
    }
}

/// The row counted more than the system says it uses, so its split is an estimate.
fn scaled(row: &VolumeRow) -> bool {
    row.breakdown.is_some_and(|b| b.over > 0)
}
