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

//! Code highlighting for the text preview (`x2-look-reach-preview.md` 4.1).
//!
//! `syntect` parses, `two-face` supplies the syntaxes; the scopes it finds are mapped to the
//! eight [`Token`]s the theme colours (`Colors::syntax`), so no syntect theme is involved. The
//! text is hostile: a file over [`MAX_HIGHLIGHT_BYTES`] or a line over [`MAX_HIGHLIGHT_LINE`]
//! bytes stays plain, a parse error ends the highlighting and keeps what was found, and the
//! cancel flag is read between lines.
//!
//! Spans are byte ranges into the text. The spans of a preview are kept with it and so count in
//! its cache cost; they are dropped with the preview.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

/// Files over this are not highlighted.
pub const MAX_HIGHLIGHT_BYTES: usize = 5 * 1024 * 1024;
/// A line over this many bytes is left plain.
pub const MAX_HIGHLIGHT_LINE: usize = 10_000;

/// What a run of code is, as far as colour goes. Text with no token is drawn in `ink`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Token {
    Comment,
    Keyword,
    String,
    Number,
    Function,
    Type,
    Constant,
    Punct,
}

impl Token {
    /// Number of tokens, the length of `Colors::syntax`.
    pub const COUNT: usize = 8;
}

/// A coloured run: a byte range of the text, or of one row once a preview has split it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub token: Token,
}

/// The syntaxes, loaded on first use (a few tens of milliseconds, on a background thread).
fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

/// The scope prefixes and the token each gives. A scope matches when the prefix is a prefix of
/// it; the stack is read from the innermost scope outwards and the first match wins.
/// Punctuation has no entry on purpose: a quote takes the colour of its string.
fn table() -> &'static [(Scope, Token)] {
    static TABLE: OnceLock<Vec<(Scope, Token)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        const ROWS: &[(&str, Token)] = &[
            ("comment", Token::Comment),
            ("string", Token::String),
            ("constant.numeric", Token::Number),
            ("constant.character.escape", Token::Constant),
            ("constant", Token::Constant),
            ("keyword.operator", Token::Punct),
            ("keyword", Token::Keyword),
            ("storage", Token::Keyword),
            ("entity.name.function", Token::Function),
            ("support.function", Token::Function),
            ("variable.function", Token::Function),
            ("entity.name.type", Token::Type),
            ("entity.name.class", Token::Type),
            ("entity.name.struct", Token::Type),
            ("entity.name.enum", Token::Type),
            ("entity.name.trait", Token::Type),
            ("entity.other.inherited-class", Token::Type),
            ("support.type", Token::Type),
            ("support.class", Token::Type),
            ("support.constant", Token::Constant),
            ("variable.language", Token::Constant),
            ("entity.name.tag", Token::Keyword),
            ("entity.other.attribute-name", Token::Function),
            ("markup.heading", Token::Keyword),
            ("meta.annotation", Token::Function),
        ];
        ROWS.iter()
            .filter_map(|&(name, token)| Scope::new(name).ok().map(|scope| (scope, token)))
            .collect()
    })
}

/// The token for a scope stack, innermost scope first.
fn token_of(stack: &ScopeStack) -> Option<Token> {
    let table = table();
    stack.as_slice().iter().rev().find_map(|scope| {
        table
            .iter()
            .find(|(prefix, _)| prefix.is_prefix_of(*scope))
            .map(|&(_, token)| token)
    })
}

/// The syntax for a file: by name and extension, then by the first line (a shebang or a
/// modeline). `None` for plain text.
fn syntax_for(name: &str, first_line: &str) -> Option<&'static SyntaxReference> {
    let set = syntaxes();
    let lower = name.to_ascii_lowercase();
    let extension = lower.rsplit_once('.').map(|(_, extension)| extension);
    let found = set
        .find_syntax_by_extension(name)
        .or_else(|| extension.and_then(|extension| set.find_syntax_by_extension(extension)))
        .or_else(|| set.find_syntax_by_extension(&lower))
        .or_else(|| set.find_syntax_by_first_line(first_line));
    found.filter(|syntax| syntax.name != "Plain Text")
}

/// Highlights `text`. `None` when the file is not code, is too big, or the work was cancelled;
/// otherwise the coloured runs in order, with no overlaps. Runs of one token that touch are
/// joined.
pub fn highlight(text: &str, name: &str, cancel: &AtomicBool) -> Option<Vec<Span>> {
    if text.is_empty() || text.len() > MAX_HIGHLIGHT_BYTES {
        return None;
    }
    let first = text.lines().next().unwrap_or_default();
    let syntax = syntax_for(name, first)?;
    let set = syntaxes();
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut base = 0usize;
    for line in text.split_inclusive('\n') {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let at = base;
        base += line.len();
        if line.len() > MAX_HIGHLIGHT_LINE {
            continue;
        }
        let Ok(ops) = state.parse_line(line, set) else {
            // A parse failure: keep what was found.
            break;
        };
        let mut from = 0usize;
        for (to, op) in ops {
            let to = to.min(line.len());
            if to > from {
                push(&mut spans, at + from, at + to, token_of(&stack));
            }
            from = to;
            if stack.apply(&op).is_err() {
                return Some(spans);
            }
        }
        if line.len() > from {
            push(&mut spans, at + from, at + line.len(), token_of(&stack));
        }
    }
    Some(spans)
}

/// Adds a run, joining it to the previous one when they touch and agree.
fn push(spans: &mut Vec<Span>, start: usize, end: usize, token: Option<Token>) {
    let Some(token) = token else { return };
    let (Ok(start), Ok(end)) = (u32::try_from(start), u32::try_from(end)) else {
        return;
    };
    if let Some(last) = spans.last_mut()
        && last.end == start
        && last.token == token
    {
        last.end = end;
        return;
    }
    spans.push(Span { start, end, token });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, name: &str) -> Option<Vec<Span>> {
        highlight(text, name, &AtomicBool::new(false))
    }

    fn token_at(spans: &[Span], text: &str, needle: &str) -> Option<Token> {
        let at = u32::try_from(text.find(needle)?).ok()?;
        spans
            .iter()
            .find(|span| span.start <= at && at < span.end)
            .map(|span| span.token)
    }

    #[test]
    fn rust_gets_keywords_strings_and_comments() {
        let text = "fn main() {\n    let x = 42; // note\n    let s = \"hi\";\n}\n";
        let spans = run(text, "main.rs").expect("rust is code");
        assert_eq!(token_at(&spans, text, "fn"), Some(Token::Keyword));
        assert_eq!(token_at(&spans, text, "42"), Some(Token::Number));
        assert_eq!(token_at(&spans, text, "// note"), Some(Token::Comment));
        assert_eq!(token_at(&spans, text, "\"hi\""), Some(Token::String));
    }

    #[test]
    fn extra_syntaxes_and_shebangs_are_found() {
        assert!(run("[package]\nname = \"x\"\n", "Cargo.toml").is_some());
        assert!(run("FROM alpine\nRUN ls\n", "Dockerfile").is_some());
        assert!(run("const x: number = 1;\n", "a.ts").is_some());
        assert!(run("#!/bin/sh\necho hi\n", "script").is_some());
    }

    #[test]
    fn plain_text_is_not_highlighted() {
        assert!(run("just words\n", "notes.txt").is_none());
        assert!(run("just words\n", "README").is_none());
    }

    #[test]
    fn hostile_input_stays_plain_or_bounded() {
        // A huge file.
        let big = "a".repeat(MAX_HIGHLIGHT_BYTES + 1);
        assert!(run(&big, "a.rs").is_none());
        // A line over the cap is skipped; its neighbours still colour.
        let long = format!("// {}\nfn a() {{}}\n", "x".repeat(MAX_HIGHLIGHT_LINE + 1));
        let spans = run(&long, "a.rs").expect("code");
        assert_eq!(token_at(&spans, &long, "fn"), Some(Token::Keyword));
        assert_eq!(token_at(&spans, &long, "xxx"), None);
        // Unbalanced and binary-looking input must not panic or loop.
        let junk = "{{{{ \"\"\" /* ' \u{0}\u{1}\n".repeat(500);
        let _ = run(&junk, "a.rs");
        let _ = run(&junk, "a.py");
        let _ = run(&junk, "a.html");
        // Cancelled work gives nothing.
        assert!(highlight("fn a() {}\n", "a.rs", &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn spans_are_ordered_in_bounds_and_on_char_boundaries() {
        let text = "let s = \"héllo ✓\"; // ünï\n".repeat(20);
        let spans = run(&text, "a.js").expect("code");
        let mut end = 0;
        for span in &spans {
            assert!(span.start >= end && span.start < span.end);
            assert!(text.is_char_boundary(span.start as usize));
            assert!(text.is_char_boundary(span.end as usize));
            end = span.end;
        }
        assert!(end as usize <= text.len());
    }
}
