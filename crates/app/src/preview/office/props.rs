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

//! The document facts of an Office file for Properties' Document section (X2 P5): title, author,
//! pages, words and so on, from `docProps/core.xml` and `app.xml` (Office Open XML) or `meta.xml`
//! (OpenDocument). Hostile like the rest of the package: the same caps, a few KB of text kept.

use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use super::package::{Ev, Package, walk};
use super::{MAX_FILE, format_of};

/// Longest value kept for one fact.
const MAX_VALUE: usize = 200;
/// Largest property part read.
const MAX_PROPS: u64 = 256 * 1024;

/// Whether `name` is an Office or OpenDocument file this module reads by extension.
pub fn is_office_name(name: &str) -> bool {
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some(
            "docx"
                | "docm"
                | "dotx"
                | "xlsx"
                | "xlsm"
                | "xltx"
                | "pptx"
                | "pptm"
                | "ppsx"
                | "potx"
                | "odt"
                | "ott"
                | "ods"
                | "ots"
        )
    )
}

/// Label and value pairs for the file at `path`; empty when it cannot be read.
pub fn facts(path: &Path, name: &str) -> Vec<(&'static str, String)> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_FILE
    {
        return Vec::new();
    }
    if format_of(name, &bytes).is_none() {
        return Vec::new();
    }
    catch_unwind(AssertUnwindSafe(|| of_package(bytes))).unwrap_or_default()
}

fn of_package(bytes: Vec<u8>) -> Vec<(&'static str, String)> {
    let Ok(mut package) = Package::open(bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for part in ["docProps/core.xml", "docProps/app.xml", "meta.xml"] {
        if let Ok(Some((xml, _))) = package.read(part, MAX_PROPS) {
            read_part(&xml, &mut out);
        }
    }
    out
}

/// Pulls the known properties out of one property part, first value of each label wins.
fn read_part(xml: &[u8], out: &mut Vec<(&'static str, String)>) {
    let mut element = String::new();
    let mut text = String::new();
    let _ = walk(xml, |event| {
        match event {
            Ev::Start(name, attrs) => {
                element = name.to_owned();
                text.clear();
                // OpenDocument keeps its counts as attributes of one element.
                if name == "document-statistic" {
                    for (key, label) in [
                        ("page-count", "Pages"),
                        ("word-count", "Words"),
                        ("character-count", "Characters"),
                        ("table-count", "Tables"),
                    ] {
                        if let Some(value) = attrs.get(key) {
                            push(out, label, value.to_owned());
                        }
                    }
                }
            }
            Ev::Text(chunk) => {
                if text.len() < MAX_VALUE * 2 {
                    text.push_str(chunk);
                }
            }
            Ev::End(name) => {
                if name == element
                    && let Some(label) = label_of(name)
                {
                    push(out, label, std::mem::take(&mut text));
                }
                element.clear();
            }
        }
        Ok(true)
    });
}

fn label_of(element: &str) -> Option<&'static str> {
    Some(match element {
        "title" => "Title",
        "subject" => "Subject",
        "creator" | "initial-creator" => "Author",
        "lastModifiedBy" => "Last saved by",
        "created" | "creation-date" => "Created",
        "modified" | "date" => "Modified",
        "Pages" => "Pages",
        "Words" => "Words",
        "Slides" => "Slides",
        "Application" | "generator" => "Application",
        "Company" => "Company",
        _ => return None,
    })
}

fn push(out: &mut Vec<(&'static str, String)>, label: &'static str, value: String) {
    let value = value.trim();
    if value.is_empty() || value == "0" || out.iter().any(|(held, _)| *held == label) {
        return;
    }
    let value: String = value.chars().take(MAX_VALUE).collect();
    out.push((label, value));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_and_app_properties_become_facts() {
        let mut out = Vec::new();
        read_part(
            b"<cp:coreProperties><dc:title>Q3 report</dc:title><dc:creator>Ada</dc:creator>\
              <dcterms:modified>2026-11-01T10:00:00Z</dcterms:modified></cp:coreProperties>",
            &mut out,
        );
        read_part(
            b"<Properties><Pages>12</Pages><Words>0</Words><Application>Word</Application></Properties>",
            &mut out,
        );
        assert_eq!(
            out,
            vec![
                ("Title", "Q3 report".to_owned()),
                ("Author", "Ada".to_owned()),
                ("Modified", "2026-11-01T10:00:00Z".to_owned()),
                ("Pages", "12".to_owned()),
                ("Application", "Word".to_owned()),
            ]
        );
    }

    #[test]
    fn opendocument_statistics_are_attributes() {
        let mut out = Vec::new();
        read_part(
            b"<office:meta><meta:document-statistic meta:page-count=\"3\" meta:word-count=\"410\"/></office:meta>",
            &mut out,
        );
        assert_eq!(
            out,
            vec![("Pages", "3".to_owned()), ("Words", "410".to_owned())]
        );
    }

    #[test]
    fn junk_gives_no_facts_and_does_not_panic() {
        let mut out = Vec::new();
        read_part(b"\xff\xfe<<<not xml", &mut out);
        assert!(out.is_empty());
        assert!(facts(Path::new("no/such/file.docx"), "file.docx").is_empty());
        assert!(is_office_name("A.DOCX") && !is_office_name("a.txt"));
    }
}
