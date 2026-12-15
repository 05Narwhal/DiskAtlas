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

//! The text of an in-place rename (`r1-redesign.md` 4): a name with a caret and a selection.
//! Pure, so the editing rules are tested without a window. Offsets are byte offsets on character
//! boundaries.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::ops::stem_len;

/// A name being edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameEdit {
    text: String,
    /// Where the selection started.
    anchor: usize,
    /// Where the caret is.
    cursor: usize,
}

impl RenameEdit {
    /// Starts on `name` with its stem selected, not the extension.
    pub fn new(name: &str) -> Self {
        Self {
            text: name.to_owned(),
            anchor: 0,
            cursor: stem_len(name),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The selected bytes (empty when there is only a caret).
    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    /// Where the caret is: the moving end of the selection.
    pub fn caret(&self) -> usize {
        self.cursor
    }

    /// Types `typed`, replacing the selection. Control characters are dropped.
    pub fn insert(&mut self, typed: &str) {
        let clean: String = typed.chars().filter(|c| !c.is_control()).collect();
        if clean.is_empty() {
            return;
        }
        let range = self.selection();
        self.text.replace_range(range.clone(), &clean);
        self.cursor = range.start + clean.len();
        self.anchor = self.cursor;
    }

    /// Backspace: the selection, or the character before the caret.
    pub fn backspace(&mut self) {
        if self.selection().is_empty() {
            let before = self.prev(self.cursor);
            self.anchor = before;
        }
        self.remove_selection();
    }

    /// Delete: the selection, or the character after the caret.
    pub fn delete(&mut self) {
        if self.selection().is_empty() {
            self.cursor = self.next(self.cursor);
        }
        self.remove_selection();
    }

    fn remove_selection(&mut self) {
        let range = self.selection();
        self.text.replace_range(range.clone(), "");
        self.cursor = range.start;
        self.anchor = range.start;
    }

    pub fn left(&mut self, extend: bool) {
        let to = if !extend && !self.selection().is_empty() {
            self.selection().start
        } else {
            self.prev(self.cursor)
        };
        self.place(to, extend);
    }

    pub fn right(&mut self, extend: bool) {
        let to = if !extend && !self.selection().is_empty() {
            self.selection().end
        } else {
            self.next(self.cursor)
        };
        self.place(to, extend);
    }

    /// Ctrl+Left: the caret to the start of the word before it (`word_before`).
    pub fn word_left(&mut self, extend: bool) {
        let to = if !extend && !self.selection().is_empty() {
            self.selection().start
        } else {
            word_before(&self.text, self.cursor)
        };
        self.place(to, extend);
    }

    /// Ctrl+Right: the caret to the end of the word after it (`word_after`).
    pub fn word_right(&mut self, extend: bool) {
        let to = if !extend && !self.selection().is_empty() {
            self.selection().end
        } else {
            word_after(&self.text, self.cursor)
        };
        self.place(to, extend);
    }

    /// Ctrl+Backspace: the selection, or back to the start of the word before the caret.
    pub fn delete_word_back(&mut self) {
        if self.selection().is_empty() {
            self.anchor = word_before(&self.text, self.cursor);
        }
        self.remove_selection();
    }

    /// Ctrl+Delete: the selection, or on to the end of the word after the caret.
    pub fn delete_word_forward(&mut self) {
        if self.selection().is_empty() {
            self.cursor = word_after(&self.text, self.cursor);
        }
        self.remove_selection();
    }

    pub fn home(&mut self, extend: bool) {
        self.place(0, extend);
    }

    pub fn end(&mut self, extend: bool) {
        self.place(self.text.len(), extend);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    /// A press at byte `offset` (a char boundary): one click puts the caret there (Shift extends
    /// the selection), two select the word there, three or more select everything (Y1 item 20).
    pub fn press(&mut self, offset: usize, clicks: usize, shift: bool) {
        let offset = self.clamp_boundary(offset);
        match clicks {
            0 | 1 => self.place(offset, shift),
            2 => {
                self.anchor = word_before(&self.text, word_after(&self.text, offset));
                self.cursor = word_after(&self.text, self.anchor);
            }
            _ => self.select_all(),
        }
    }

    /// The pointer dragged to `offset` with the button held: the selection follows it.
    pub fn drag_to(&mut self, offset: usize) {
        let offset = self.clamp_boundary(offset);
        self.place(offset, true);
    }

    /// `offset` moved down to a grapheme boundary inside the text (a press inside an emoji
    /// lands before it).
    fn clamp_boundary(&self, offset: usize) -> usize {
        let mut at = offset.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        self.text
            .grapheme_indices(true)
            .map(|(start, _)| start)
            .take_while(|&start| start <= at)
            .last()
            .map_or(at, |start| if at == self.text.len() { at } else { start })
    }

    fn place(&mut self, to: usize, extend: bool) {
        self.cursor = to;
        if !extend {
            self.anchor = to;
        }
    }

    /// The start of the grapheme before `from`: an emoji with its joiners and modifiers, a
    /// letter with its accents, a flag or a keycap is one step.
    fn prev(&self, from: usize) -> usize {
        self.text[..from]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(at, _)| at)
    }

    fn next(&self, from: usize) -> usize {
        self.text[from..]
            .graphemes(true)
            .next()
            .map_or(from, |g| from + g.len())
    }
}

/// A character's part in word jumps: spaces and punctuation (`.`, `-`, `_` included) are stops
/// between words, everything else (letters, digits, marks) is inside one.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || (!c.is_whitespace() && !c.is_ascii_punctuation() && !c.is_control())
}

/// The start of the word before `from`: skips stops backward, then the word's characters.
/// `from` is a character boundary of `text`; so is the result.
pub fn word_before(text: &str, from: usize) -> usize {
    let mut at = from;
    let mut chars = text[..from].char_indices().rev().peekable();
    while let Some(&(i, c)) = chars.peek() {
        if is_word(c) {
            break;
        }
        at = i;
        chars.next();
    }
    for (i, c) in chars {
        if !is_word(c) {
            break;
        }
        at = i;
    }
    at
}

/// The end of the word after `from`: skips stops forward, then the word's characters.
pub fn word_after(text: &str, from: usize) -> usize {
    let mut at = from;
    let mut chars = text[from..].char_indices().peekable();
    while let Some(&(i, c)) = chars.peek() {
        if is_word(c) {
            break;
        }
        at = from + i + c.len_utf8();
        chars.next();
    }
    for (i, c) in chars {
        if !is_word(c) {
            break;
        }
        at = from + i + c.len_utf8();
    }
    at
}

/// The text a keystroke types, if any. GPUI 0.2.2 on Windows gives Space no `key_char`
/// (`parse_immutable`), so the named key is read as a space (X9 item 4). A shortcut types nothing.
pub fn typed(keystroke: &gpui::Keystroke) -> Option<&str> {
    let m = keystroke.modifiers;
    if m.control || m.alt || m.platform {
        return None;
    }
    if keystroke.key == "space" {
        return Some(" ");
    }
    keystroke.key_char.as_deref()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_caret_and_backspace_move_by_grapheme_not_by_code_point() {
        // A family (7 code points), a keycap, a flag and e + combining acute, each one step.
        let text = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}1\u{FE0F}\u{20E3}\u{1F1E9}\u{1F1EA}e\u{301}x";
        let mut edit = RenameEdit::new(text);
        edit.end(false);
        edit.left(false);
        assert_eq!(&edit.text()[edit.caret()..], "x");
        edit.left(false);
        assert_eq!(&edit.text()[edit.caret()..], "e\u{301}x");
        edit.left(false);
        assert_eq!(&edit.text()[edit.caret()..], "\u{1F1E9}\u{1F1EA}e\u{301}x");
        // Backspace removes the whole keycap before the flag.
        edit.backspace();
        assert!(!edit.text().contains('\u{20E3}'));
        edit.home(false);
        edit.right(false);
        assert_eq!(&edit.text()[edit.caret()..], "\u{1F1E9}\u{1F1EA}e\u{301}x");
        // A press inside the family lands before it.
        edit.press(5, 1, false);
        assert_eq!(edit.caret(), 0);
    }

    use super::*;

    #[test]
    fn a_press_places_the_caret_and_double_and_triple_select_word_and_all() {
        let mut edit = RenameEdit::new("my photo-final.jpg");
        edit.press(5, 1, false);
        assert!(edit.selection().is_empty());
        assert_eq!(edit.caret(), 5);
        edit.press(5, 2, false);
        assert_eq!(&edit.text()[edit.selection()], "photo");
        edit.press(5, 3, false);
        assert_eq!(edit.selection(), 0..edit.text().len());
        // Shift extends from the caret; a drag keeps the anchor; an offset inside a char is floored.
        edit.press(2, 1, false);
        edit.press(8, 1, true);
        assert_eq!(edit.selection(), 2..8);
        edit.drag_to(4);
        assert_eq!(edit.selection(), 2..4);
        let mut wide = RenameEdit::new("é.txt");
        wide.press(1, 1, false);
        assert_eq!(wide.caret(), 0);
    }

    #[test]
    fn starts_with_the_stem_selected() {
        let edit = RenameEdit::new("photo.jpg");
        assert_eq!(edit.selection(), 0..5);
        assert_eq!(RenameEdit::new(".hidden").selection(), 0..7);
    }

    #[test]
    fn typing_replaces_the_selection_and_drops_control_characters() {
        let mut edit = RenameEdit::new("photo.jpg");
        edit.insert("new\n");
        assert_eq!(edit.text(), "new.jpg");
        assert_eq!(edit.caret(), 3);
        assert!(edit.selection().is_empty());
    }

    #[test]
    fn editing_respects_character_boundaries() {
        let mut edit = RenameEdit::new("é\u{1F600}x");
        edit.end(false);
        edit.left(false);
        edit.left(false);
        assert_eq!(edit.caret(), "é".len());
        edit.backspace();
        assert_eq!(edit.text(), "\u{1F600}x");
        edit.delete();
        assert_eq!(edit.text(), "x");
        // Both ends are quiet.
        edit.backspace();
        edit.left(false);
        edit.delete();
        edit.delete();
        assert_eq!(edit.text(), "");
    }

    #[test]
    fn shift_extends_and_a_plain_arrow_collapses_to_the_edge() {
        let mut edit = RenameEdit::new("abcd");
        edit.home(false);
        edit.right(true);
        edit.right(true);
        assert_eq!(edit.selection(), 0..2);
        edit.right(false);
        assert_eq!((edit.caret(), edit.selection()), (2, 2..2));
    }

    #[test]
    fn word_jumps_stop_at_spaces_dots_dashes_and_underscores() {
        let text = "my_file-name v2.final.txt";
        assert_eq!(word_before(text, text.len()), text.len() - 3);
        assert_eq!(word_before(text, text.len() - 3), text.len() - 9);
        assert_eq!(word_before(text, 0), 0);
        assert_eq!(word_after(text, 0), 2);
        assert_eq!(word_after(text, 2), 7);
        assert_eq!(word_after(text, text.len()), text.len());
        // Multibyte text stays on boundaries.
        let wide = "é\u{1F600} x";
        assert!(wide.is_char_boundary(word_after(wide, 0)));
        assert!(wide.is_char_boundary(word_before(wide, wide.len())));
    }

    #[test]
    fn word_edits_move_and_delete_by_word() {
        let mut edit = RenameEdit::new("one two three.txt");
        edit.end(false);
        edit.word_left(false);
        assert_eq!(edit.caret(), "one two three.".len());
        edit.word_left(true);
        assert_eq!(edit.selection(), "one two ".len().."one two three.".len());
        edit.delete_word_back();
        assert_eq!(edit.text(), "one two txt");
        edit.home(false);
        edit.delete_word_forward();
        assert_eq!(edit.text(), " two txt");
        edit.word_right(false);
        assert_eq!(edit.caret(), 4);
    }
}
