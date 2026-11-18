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

//! The zip container and the XML reader every Office format shares (X2 P5, spec §4.5).
//!
//! The file is hostile. Entries are capped in number, each part read is capped in size (a bomb
//! is cut off, not inflated), the whole read has one budget, a part that expands more than 200
//! to 1 is refused, and XML nests at most [`MAX_DEPTH`] deep.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use anyhow::{Context as _, Result, anyhow, bail};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

/// Most entries a package may hold.
pub const MAX_ENTRIES: usize = 10_000;
/// Most bytes of one XML part read (20 MB).
pub const MAX_PART: u64 = 20 * 1024 * 1024;
/// Most bytes of one picture read.
pub const MAX_PICTURE: u64 = 8 * 1024 * 1024;
/// Most bytes read from the whole package.
pub const MAX_TOTAL: u64 = 160 * 1024 * 1024;
/// Deepest XML nesting.
pub const MAX_DEPTH: usize = 256;
/// A part larger than 1 MiB that inflates more than this many times is refused.
const MAX_RATIO: u64 = 200;

/// An opened package and what is left of its read budget.
pub struct Package {
    zip: ZipArchive<Cursor<Vec<u8>>>,
    budget: u64,
}

impl Package {
    pub fn open(bytes: Vec<u8>) -> Result<Self> {
        let zip = ZipArchive::new(Cursor::new(bytes))
            .map_err(|_| anyhow!("This is not a valid Office document."))?;
        if zip.len() > MAX_ENTRIES {
            bail!("This Office document holds too many parts to preview.");
        }
        Ok(Self {
            zip,
            budget: MAX_TOTAL,
        })
    }

    /// Every part name, for the formats that find slides by name.
    pub fn names(&self) -> Vec<String> {
        self.zip
            .file_names()
            .flatten()
            .map(|name| name.into_owned())
            .collect()
    }

    /// Reads up to `cap` bytes of part `name`: `None` when absent, and whether the cap cut it.
    pub fn read(&mut self, name: &str, cap: u64) -> Result<Option<(Vec<u8>, bool)>> {
        let Some(index) = self.zip.index_for_name(name) else {
            return Ok(None);
        };
        let mut file = self
            .zip
            .by_index(index)
            .map_err(|_| anyhow!("This Office document is password protected or damaged."))?;
        let (size, packed) = (file.size(), file.compressed_size());
        if size > 1024 * 1024 && packed.saturating_mul(MAX_RATIO) < size {
            bail!("This Office document expands far too much to preview.");
        }
        let cap = cap.min(self.budget);
        if cap == 0 {
            bail!("This Office document is too large to preview.");
        }
        let mut bytes = Vec::new();
        file.by_ref()
            .take(cap + 1)
            .read_to_end(&mut bytes)
            .with_context(|| format!("The part {name} could not be read"))?;
        let truncated = bytes.len() as u64 > cap;
        if truncated {
            bytes.truncate(usize::try_from(cap).unwrap_or(usize::MAX));
        }
        self.budget = self.budget.saturating_sub(bytes.len() as u64);
        Ok(Some((bytes, truncated)))
    }

    /// An XML part, or an error saying which one is missing.
    pub fn xml(&mut self, name: &str) -> Result<(Vec<u8>, bool)> {
        self.read(name, MAX_PART)?
            .ok_or_else(|| anyhow!("This Office document has no {name}."))
    }

    /// The relationships of the part at `part` (`word/document.xml` has
    /// `word/_rels/document.xml.rels`): id to resolved part name.
    pub fn relationships(&mut self, part: &str) -> HashMap<String, String> {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let rels = if dir.is_empty() {
            format!("_rels/{file}.rels")
        } else {
            format!("{dir}/_rels/{file}.rels")
        };
        let mut map = HashMap::new();
        if let Ok(Some((bytes, _))) = self.read(&rels, 1024 * 1024) {
            let _ = walk(&bytes, |event| {
                if let Ev::Start("Relationship", attrs) = event
                    && let (Some(id), Some(target)) = (attrs.get("Id"), attrs.get("Target"))
                    && attrs.get("TargetMode") != Some("External")
                    && map.len() < 10_000
                {
                    map.insert(id.to_owned(), resolve(dir, target));
                }
                Ok(true)
            });
        }
        map
    }
}

/// `target` relative to the directory `dir`, as a part name (`..` and absolute targets handled).
pub fn resolve(dir: &str, target: &str) -> String {
    let mut parts: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        dir.split('/').filter(|part| !part.is_empty()).collect()
    };
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// The attributes of one start tag. Keys are looked up by their full name (`r:id`) or, failing
/// that, their local name (`id`).
pub struct Attrs(Vec<(String, String)>);

impl Attrs {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(full, _)| full == key)
            .or_else(|| {
                self.0
                    .iter()
                    .find(|(full, _)| full.rsplit(':').next() == Some(key))
            })
            .map(|(_, value)| value.as_str())
    }
}

/// What the walk shows its callback. Element names are local (`w:p` is `p`).
pub enum Ev<'a> {
    Start(&'a str, &'a Attrs),
    End(&'a str),
    Text(&'a str),
}

fn local(name: &[u8]) -> String {
    let name = String::from_utf8_lossy(name);
    name.rsplit(':').next().unwrap_or_default().to_owned()
}

fn attributes(tag: &BytesStart<'_>) -> Attrs {
    let mut out = Vec::new();
    // At most 64 attributes are kept: an element with thousands is not Office.
    for attr in tag.attributes().with_checks(false).flatten().take(64) {
        let key = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map(|value| value.into_owned())
            .unwrap_or_else(|_| String::from_utf8_lossy(&attr.value).into_owned());
        out.push((key, value));
    }
    Attrs(out)
}

/// The character `&#65;` or `&#x41;` stands for (`digits` is what sits between `&` and `;`).
fn char_reference(digits: &[u8]) -> Option<char> {
    let digits = std::str::from_utf8(digits).ok()?.strip_prefix('#')?;
    let code = match digits.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => digits.parse().ok()?,
    };
    char::from_u32(code)
}

/// Walks `bytes` as XML. The callback returns `false` to stop early. Entity and character
/// references are resolved and arrive as text; a self-closing tag is a start and an end.
pub fn walk(bytes: &[u8], mut each: impl FnMut(Ev<'_>) -> Result<bool>) -> Result<()> {
    let mut reader = Reader::from_reader(bytes);
    let mut depth = 0usize;
    loop {
        let event = reader
            .read_event()
            .map_err(|_| anyhow!("This Office document has damaged XML."))?;
        let keep_going = match event {
            Event::Start(tag) => {
                depth += 1;
                if depth > MAX_DEPTH {
                    bail!("This Office document nests too deeply to preview.");
                }
                each(Ev::Start(&local(tag.name().as_ref()), &attributes(&tag)))?
            }
            Event::Empty(tag) => {
                let name = local(tag.name().as_ref());
                if depth + 1 > MAX_DEPTH {
                    bail!("This Office document nests too deeply to preview.");
                }
                each(Ev::Start(&name, &attributes(&tag)))? && each(Ev::End(&name))?
            }
            Event::End(tag) => {
                depth = depth.saturating_sub(1);
                each(Ev::End(&local(tag.name().as_ref())))?
            }
            Event::Text(text) => each(Ev::Text(&String::from_utf8_lossy(&text)))?,
            Event::CData(data) => each(Ev::Text(&String::from_utf8_lossy(&data)))?,
            Event::GeneralRef(reference) => {
                let text = match &*reference {
                    b"amp" => Some('&'),
                    b"lt" => Some('<'),
                    b"gt" => Some('>'),
                    b"quot" => Some('"'),
                    b"apos" => Some('\''),
                    other => char_reference(other),
                };
                match text {
                    Some(c) => each(Ev::Text(c.encode_utf8(&mut [0; 4])))?,
                    None => true,
                }
            }
            Event::Eof => return Ok(()),
            _ => true,
        };
        if !keep_going {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_resolve_against_their_part() {
        assert_eq!(resolve("word", "media/a.png"), "word/media/a.png");
        assert_eq!(
            resolve("xl/worksheets", "../sharedStrings.xml"),
            "xl/sharedStrings.xml"
        );
        assert_eq!(resolve("word", "/word/media/b.png"), "word/media/b.png");
        assert_eq!(resolve("", "../../x"), "x");
    }

    #[test]
    fn entities_arrive_as_text_and_depth_is_capped() {
        let mut text = String::new();
        walk(b"<a x=\"1&amp;2\"><b>a &lt; b &#65;</b></a>", |event| {
            if let Ev::Text(t) = event {
                text.push_str(t);
            }
            Ok(true)
        })
        .unwrap();
        assert_eq!(text, "a < b A");
        let deep = "<a>".repeat(MAX_DEPTH + 2);
        assert!(walk(deep.as_bytes(), |_| Ok(true)).is_err());
        assert!(walk(b"<a><b></a>", |_| Ok(true)).is_err());
    }
}
