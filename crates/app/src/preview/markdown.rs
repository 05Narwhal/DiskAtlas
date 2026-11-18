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

//! Markdown to a small document model, for the rendered preview.
//!
//! Pure and blocking: `pulldown-cmark` events in, [`Doc`] out. The file's bytes are hostile, so
//! nesting is capped at [`MAX_DEPTH`] (deeper containers are flattened to their text), the
//! document at [`MAX_BLOCKS`] blocks (the rest is dropped and `truncated` is set), and raw
//! HTML is kept as inert text and never interpreted. Design: `x1-explorer-parity.md` §4.1.

use std::iter::Peekable;
use std::sync::Arc;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// Deepest block-quote and list nesting kept. Deeper content becomes plain text.
pub const MAX_DEPTH: usize = 16;

/// Most blocks (every list item and table row counts) in one document.
pub const MAX_BLOCKS: usize = 20_000;

/// The extensions that render as Markdown.
pub fn is_markdown_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".md") || name.ends_with(".markdown")
}

/// Emphasis on a run of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Flags {
    /// Strong emphasis.
    pub bold: bool,
    /// Emphasis.
    pub italic: bool,
    /// Struck through.
    pub strike: bool,
    /// Inline code.
    pub code: bool,
    /// Underlined (Office documents; Markdown has no syntax for it).
    pub underline: bool,
}

/// A run of text with one style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// The text.
    pub text: String,
    /// Its emphasis.
    pub flags: Flags,
    /// The link it belongs to. Never followed without a confirm.
    pub link: Option<Arc<str>>,
}

/// A paragraph's worth of styled text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Inline {
    /// Runs in order; neighbours with the same style are merged.
    pub runs: Vec<Run>,
}

impl Inline {
    /// The text without styling.
    #[cfg(test)]
    pub fn plain(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }

    fn push(&mut self, text: &str, flags: Flags, link: Option<&Arc<str>>) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.runs.last_mut()
            && last.flags == flags
            && last.link.as_deref() == link.map(|l| &**l)
        {
            last.text.push_str(text);
            return;
        }
        self.runs.push(Run {
            text: text.to_owned(),
            flags,
            link: link.cloned(),
        });
    }
}

/// One list item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// `Some(checked)` for a task-list item.
    pub task: Option<bool>,
    /// The item's content.
    pub blocks: Vec<Block>,
}

/// A block of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A heading, level 1 to 6.
    Heading(u8, Inline),
    /// A paragraph.
    Paragraph(Inline),
    /// Preformatted text: a code block, or raw HTML kept as text.
    Code(String),
    /// A block quote.
    Quote(Vec<Block>),
    /// A list; `Some(first)` when numbered.
    List(Option<u64>, Vec<Item>),
    /// A table: the header row, then the body rows.
    Table(Vec<Inline>, Vec<Vec<Inline>>),
    /// A horizontal rule.
    Rule,
    /// A picture of an Office document: an index into the preview's images (Markdown never makes one).
    Image(usize),
    /// A boxed group of blocks: one slide of a presentation.
    Card(Vec<Block>),
}

/// A parsed document.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Doc {
    /// The top-level blocks.
    pub blocks: Vec<Block>,
    /// True when [`MAX_BLOCKS`] cut the document short.
    pub truncated: bool,
}

/// Parses `text`.
pub fn parse(text: &str) -> Doc {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut builder = Builder {
        events: Parser::new_ext(text, options).peekable(),
        count: 0,
        truncated: false,
    };
    let blocks = builder.blocks(0);
    Doc {
        blocks,
        truncated: builder.truncated,
    }
}

struct Builder<'a> {
    events: Peekable<Parser<'a>>,
    count: usize,
    truncated: bool,
}

/// Whether `event` belongs inside a paragraph.
fn is_inline(event: &Event<'_>) -> bool {
    match event {
        Event::Text(_)
        | Event::Code(_)
        | Event::SoftBreak
        | Event::HardBreak
        | Event::InlineHtml(_)
        | Event::InlineMath(_)
        | Event::DisplayMath(_)
        | Event::FootnoteReference(_) => true,
        Event::Start(tag) => matches!(
            tag,
            Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. }
        ),
        Event::End(tag) => matches!(
            tag,
            TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Link
                | TagEnd::Image
        ),
        _ => false,
    }
}

impl<'a> Builder<'a> {
    /// Counts one more block; false once the budget is spent.
    fn room(&mut self) -> bool {
        if self.count >= MAX_BLOCKS {
            self.truncated = true;
            return false;
        }
        self.count += 1;
        true
    }

    /// Blocks until the enclosing container's end event (left unconsumed) or the input's end.
    fn blocks(&mut self, depth: usize) -> Vec<Block> {
        let mut out = Vec::new();
        while let Some(event) = self.events.peek() {
            if self.truncated {
                break;
            }
            match event {
                Event::End(_) => break,
                event if is_inline(event) => {
                    let inline = self.inline();
                    if self.room() {
                        out.push(Block::Paragraph(inline));
                    }
                }
                Event::Rule => {
                    self.events.next();
                    if self.room() {
                        out.push(Block::Rule);
                    }
                }
                Event::Start(_) => {
                    let Some(Event::Start(tag)) = self.events.next() else {
                        break;
                    };
                    if let Some(block) = self.container(tag, depth) {
                        out.push(block);
                    }
                }
                _ => {
                    self.events.next();
                }
            }
        }
        out
    }

    /// One block whose start tag has been consumed; consumes through its end.
    fn container(&mut self, tag: Tag<'a>, depth: usize) -> Option<Block> {
        if !self.room() {
            return None;
        }
        let block = match tag {
            Tag::Paragraph => Some(Block::Paragraph(self.inline())),
            Tag::Heading { level, .. } => Some(Block::Heading(level as u8, self.inline())),
            Tag::CodeBlock(_) | Tag::HtmlBlock => Some(Block::Code(self.raw_text())),
            Tag::BlockQuote(_) if depth < MAX_DEPTH => Some(Block::Quote(self.blocks(depth + 1))),
            Tag::List(first) if depth < MAX_DEPTH => Some(self.list(first, depth)),
            Tag::Table(_) => Some(self.table()),
            // A container too deep to keep, or one this preview does not draw: its text, flat.
            _ => {
                let text = self.raw_text();
                (!text.trim().is_empty()).then(|| {
                    Block::Paragraph(Inline {
                        runs: vec![Run {
                            text,
                            flags: Flags::default(),
                            link: None,
                        }],
                    })
                })
            }
        };
        // The container's end event. `blocks` and `inline` stop in front of it.
        if matches!(self.events.peek(), Some(Event::End(_))) {
            self.events.next();
        }
        block
    }

    /// Every text event up to the end of the current container, nested ones included.
    fn raw_text(&mut self) -> String {
        let mut text = String::new();
        let mut open = 0usize;
        while let Some(event) = self.events.peek() {
            match event {
                Event::Start(_) => open += 1,
                Event::End(_) if open == 0 => break,
                Event::End(_) => open -= 1,
                Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => {
                    text.push_str(t);
                }
                Event::SoftBreak | Event::HardBreak => text.push('\n'),
                _ => {}
            }
            self.events.next();
        }
        // Code blocks end with the newline of their last line.
        if text.ends_with('\n') {
            text.pop();
        }
        text
    }

    fn list(&mut self, first: Option<u64>, depth: usize) -> Block {
        let mut items = Vec::new();
        while let Some(Event::Start(Tag::Item)) = self.events.peek() {
            if self.truncated || !self.room() {
                break;
            }
            self.events.next();
            let task = match self.events.peek() {
                Some(Event::TaskListMarker(checked)) => {
                    let checked = *checked;
                    self.events.next();
                    Some(checked)
                }
                _ => None,
            };
            let blocks = self.blocks(depth + 1);
            if matches!(self.events.peek(), Some(Event::End(_))) {
                self.events.next();
            }
            items.push(Item { task, blocks });
        }
        Block::List(first, items)
    }

    fn table(&mut self) -> Block {
        let mut header = Vec::new();
        let mut rows: Vec<Vec<Inline>> = Vec::new();
        while let Some(event) = self.events.peek() {
            if self.truncated {
                break;
            }
            match event {
                Event::End(_) => break,
                Event::Start(Tag::TableHead) => {
                    self.events.next();
                    header = self.cells();
                    self.events.next(); // End(TableHead)
                }
                Event::Start(Tag::TableRow) => {
                    self.events.next();
                    if !self.room() {
                        break;
                    }
                    let row = self.cells();
                    self.events.next(); // End(TableRow)
                    rows.push(row);
                }
                _ => {
                    self.events.next();
                }
            }
        }
        Block::Table(header, rows)
    }

    /// The cells of a head or row, stopping in front of its end event.
    fn cells(&mut self) -> Vec<Inline> {
        let mut cells = Vec::new();
        while let Some(Event::Start(Tag::TableCell)) = self.events.peek() {
            self.events.next();
            cells.push(self.inline());
            if matches!(self.events.peek(), Some(Event::End(TagEnd::TableCell))) {
                self.events.next();
            }
        }
        cells
    }

    /// Styled text up to the first event that is not inline (left unconsumed).
    fn inline(&mut self) -> Inline {
        let mut out = Inline::default();
        let mut flags = Flags::default();
        let mut links: Vec<Arc<str>> = Vec::new();
        // Counters, not recursion: nesting depth costs nothing.
        let (mut bold, mut italic, mut strike) = (0u32, 0u32, 0u32);
        while let Some(event) = self.events.peek() {
            if !is_inline(event) {
                break;
            }
            let Some(event) = self.events.next() else {
                break;
            };
            match event {
                Event::Text(t)
                | Event::InlineHtml(t)
                | Event::InlineMath(t)
                | Event::DisplayMath(t) => {
                    out.push(&t, flags, links.last());
                }
                Event::Code(t) => {
                    let code = Flags {
                        code: true,
                        ..flags
                    };
                    out.push(&t, code, links.last());
                }
                Event::SoftBreak => out.push(" ", flags, links.last()),
                Event::HardBreak => out.push("\n", flags, links.last()),
                Event::FootnoteReference(t) => out.push(&format!("[{t}]"), flags, None),
                Event::Start(Tag::Emphasis) => italic += 1,
                Event::Start(Tag::Strong) => bold += 1,
                Event::Start(Tag::Strikethrough) => strike += 1,
                Event::Start(Tag::Link { dest_url, .. }) => links.push(Arc::from(&*dest_url)),
                Event::Start(Tag::Image { .. }) => out.push("[image: ", flags, links.last()),
                Event::End(TagEnd::Emphasis) => italic = italic.saturating_sub(1),
                Event::End(TagEnd::Strong) => bold = bold.saturating_sub(1),
                Event::End(TagEnd::Strikethrough) => strike = strike.saturating_sub(1),
                Event::End(TagEnd::Link) => {
                    links.pop();
                }
                Event::End(TagEnd::Image) => out.push("]", flags, links.last()),
                _ => {}
            }
            flags.bold = bold > 0;
            flags.italic = italic > 0;
            flags.strike = strike > 0;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(is_markdown_name("README.MD"));
        assert!(is_markdown_name("a.markdown"));
        assert!(!is_markdown_name("a.mdx"));
    }

    #[test]
    fn headings_emphasis_links_and_lists() {
        let doc =
            parse("# Title\n\nSome **bold** and [a link](http://x.test).\n\n- one\n- [x] two\n");
        assert_eq!(doc.blocks.len(), 3);
        assert!(matches!(&doc.blocks[0], Block::Heading(1, h) if h.plain() == "Title"));
        let Block::Paragraph(p) = &doc.blocks[1] else {
            panic!("paragraph")
        };
        assert!(p.runs.iter().any(|r| r.flags.bold && r.text == "bold"));
        assert!(
            p.runs
                .iter()
                .any(|r| r.link.as_deref() == Some("http://x.test") && r.text == "a link")
        );
        let Block::List(None, items) = &doc.blocks[2] else {
            panic!("list")
        };
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].task, None);
        assert_eq!(items[1].task, Some(true));
    }

    #[test]
    fn tables_and_code() {
        let doc = parse("|a|b|\n|-|-|\n|1|2|\n\n```\nlet x = 1;\n```\n");
        let Block::Table(head, rows) = &doc.blocks[0] else {
            panic!("table")
        };
        assert_eq!((head.len(), rows.len()), (2, 1));
        assert_eq!(rows[0][1].plain(), "2");
        assert_eq!(doc.blocks[1], Block::Code("let x = 1;".to_owned()));
    }

    #[test]
    fn raw_html_stays_text() {
        let doc = parse("<script>alert(1)</script>\n");
        assert!(matches!(&doc.blocks[0], Block::Code(t) if t.contains("<script>")));
    }

    #[test]
    fn hostile_nesting_is_flattened_not_recursed() {
        let deep = ">".repeat(200_000) + " end\n";
        assert!(!parse(&deep).blocks.is_empty());
        let _ = parse(&("- ".repeat(50_000) + "x\n"));
        let _ = parse(&"*a ".repeat(100_000));
    }

    #[test]
    fn block_budget_truncates() {
        let many = "- x\n".repeat(MAX_BLOCKS + 10);
        assert!(parse(&many).truncated);
    }

    #[test]
    fn empty_and_odd_input() {
        assert!(parse("").blocks.is_empty());
        let junk: String = (0..5000u32)
            .map(|i| char::from_u32(i % 0xD000).unwrap_or('?'))
            .collect();
        let _ = parse(&junk);
    }
}
