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

//! Remembers the size each folder row of the open folder last showed, so a number that changes
//! while it is on screen cross-fades (`x1` §9) and a row scrolling into view does not.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::SharedString;

/// More rows than this and the memory is dropped: a folder this large is not one whose sizes
/// are watched row by row.
const MAX_ROWS: usize = 50_000;

/// What one row showed, and its fade in progress.
struct Seen {
    text: SharedString,
    /// The text it left, when it started and the counter that keys the animation.
    fade: Option<(SharedString, Instant, u64)>,
}

/// The sizes of the open folder's rows.
#[derive(Default)]
pub struct SizeFades {
    folder: Option<PathBuf>,
    rows: HashMap<String, Seen>,
    counter: u64,
}

impl SizeFades {
    /// Notes that row `name` of `folder` shows `text` now. Returns the text to fade out and the
    /// animation key while a change is within `window`; `None` for a row seen for the first
    /// time, one that has not changed, or one with nothing to show.
    pub fn note(
        &mut self,
        folder: Option<&Path>,
        name: &str,
        text: Option<&SharedString>,
        now: Instant,
        window: Duration,
    ) -> Option<(SharedString, u64)> {
        if self.folder.as_deref() != folder || self.rows.len() > MAX_ROWS {
            self.folder = folder.map(Path::to_path_buf);
            self.rows.clear();
        }
        folder?;
        let Some(text) = text else {
            self.rows.remove(name);
            return None;
        };
        let Some(seen) = self.rows.get_mut(name) else {
            self.rows.insert(
                name.to_owned(),
                Seen {
                    text: text.clone(),
                    fade: None,
                },
            );
            return None;
        };
        if seen.text != *text {
            let running = seen
                .fade
                .as_ref()
                .is_some_and(|(_, at, _)| now.saturating_duration_since(*at) < window);
            if !running {
                self.counter += 1;
                seen.fade = Some((seen.text.clone(), now, self.counter));
            }
            seen.text = text.clone();
        }
        seen.fade
            .as_ref()
            .filter(|(_, at, _)| now.saturating_duration_since(*at) < window)
            .map(|(old, _, id)| (old.clone(), *id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Duration = Duration::from_millis(90);

    fn text(value: &str) -> SharedString {
        value.to_owned().into()
    }

    #[test]
    fn only_a_changed_number_fades() {
        let mut fades = SizeFades::default();
        let folder = Path::new("/x");
        let t0 = Instant::now();
        assert!(
            fades
                .note(Some(folder), "a", Some(&text("1 KB")), t0, WINDOW)
                .is_none()
        );
        assert!(
            fades
                .note(Some(folder), "a", Some(&text("1 KB")), t0, WINDOW)
                .is_none()
        );
        let fade = fades.note(Some(folder), "a", Some(&text("2 KB")), t0, WINDOW);
        assert_eq!(fade.map(|(old, _)| old), Some(text("1 KB")));
        // Over once the window passes; a further change during it keeps the same fade.
        let id = fades
            .note(Some(folder), "a", Some(&text("3 KB")), t0, WINDOW)
            .map(|f| f.1);
        assert_eq!(id, Some(1));
        let later = t0 + WINDOW * 2;
        assert!(
            fades
                .note(Some(folder), "a", Some(&text("3 KB")), later, WINDOW)
                .is_none()
        );
    }

    #[test]
    fn another_folder_or_no_text_forgets() {
        let mut fades = SizeFades::default();
        let t0 = Instant::now();
        fades.note(Some(Path::new("/x")), "a", Some(&text("1 KB")), t0, WINDOW);
        // The same name in another folder is a first sight, not a change.
        assert!(
            fades
                .note(Some(Path::new("/y")), "a", Some(&text("9 KB")), t0, WINDOW)
                .is_none()
        );
        // A row with nothing to show is dropped; its next number is a first sight.
        fades.note(Some(Path::new("/y")), "a", None, t0, WINDOW);
        assert!(
            fades
                .note(Some(Path::new("/y")), "a", Some(&text("1 KB")), t0, WINDOW)
                .is_none()
        );
        // Not a host folder: nothing is tracked.
        assert!(
            fades
                .note(None, "a", Some(&text("1 KB")), t0, WINDOW)
                .is_none()
        );
    }
}
