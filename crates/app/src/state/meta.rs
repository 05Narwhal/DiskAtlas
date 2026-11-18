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

//! The way other features add sections to the Properties window (`x2` 2.5, "MetaProvider").
//!
//! A provider says which files it knows something about and returns rows for them; the window
//! runs every provider that applies on the background executor, one section each, and draws
//! the result like any other section (collapsible, with the collapse remembered). So Media (P3),
//! Document (P4, P5) and Labels, rating and comment (S8) add sections without touching the
//! window's layout. A provider sees the file's path on this computer only: files inside a disk
//! have no section from a provider until one needs it.
//!
//! The provider's file is hostile input. A provider reads it with caps and never panics; the
//! window runs it off the UI thread and drops a result that arrives for a window that has moved
//! on.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, Global};

use crate::state::facts::Fact;

/// What a provider is asked about.
#[derive(Debug, Clone)]
pub struct MetaRequest {
    /// The file on this computer.
    pub path: PathBuf,
    /// Its name, for kind checks that go by extension.
    pub name: String,
}

/// One source of Properties rows.
pub trait MetaProvider: Send + Sync {
    /// The key of its section: stored in the collapsed list, and the title is looked up from it
    /// (`SectionId::title`). It must be one of [`PROVIDED_IDS`].
    fn id(&self) -> &'static str;

    /// Whether the section is offered for this file. Cheap: it looks at the name only.
    fn applies(&self, request: &MetaRequest) -> bool;

    /// The rows. Blocking, runs on a background thread. Empty means the section is not drawn.
    fn rows(&self, request: &MetaRequest) -> Vec<Fact>;
}

/// Every section key a provider may use. A new provider adds its key here and its title in
/// `SectionId::title`.
pub const PROVIDED_IDS: [&str; 3] = ["media", "document", "labels"];

/// A provider and the request it will be asked.
pub type Offer = (Arc<dyn MetaProvider>, MetaRequest);

/// The providers of this run, in the order their sections are drawn.
#[derive(Default, Clone)]
pub struct MetaProviders(Vec<Arc<dyn MetaProvider>>);

impl Global for MetaProviders {}

impl MetaProviders {
    /// The providers that apply to `request`.
    pub fn applying(&self, request: &MetaRequest) -> Vec<Arc<dyn MetaProvider>> {
        self.0
            .iter()
            .filter(|provider| provider.applies(request))
            .cloned()
            .collect()
    }
}

/// Adds `provider`. A second provider with the same id replaces the first.
pub fn register(cx: &mut App, provider: Arc<dyn MetaProvider>) {
    let providers = cx.default_global::<MetaProviders>();
    providers.0.retain(|held| held.id() != provider.id());
    providers.0.push(provider);
}

/// The providers the app ships with.
pub fn register_builtin(cx: &mut App) {
    register(cx, Arc::new(MediaMeta));
    register(cx, Arc::new(DocumentMeta));
}

/// The Media section: what ffprobe says about a video or audio file (P3).
struct MediaMeta;

impl MetaProvider for MediaMeta {
    fn id(&self) -> &'static str {
        "media"
    }

    fn applies(&self, request: &MetaRequest) -> bool {
        crate::preview::media::MediaKind::of_name(&request.name).is_some()
    }

    fn rows(&self, request: &MetaRequest) -> Vec<Fact> {
        // No ffmpeg beside the app: no section, and the Quick Look tab already says so.
        let Some(ffmpeg) = crate::media::ffmpeg::get() else {
            return Vec::new();
        };
        let Ok(probe) = ffmpeg.probe(&request.path, None) else {
            return Vec::new();
        };
        crate::preview::media::facts_of(&probe)
            .into_iter()
            .map(|(label, value)| Fact::new(label, value))
            .collect()
    }
}

/// The Document section: the information of a PDF and of an Office or OpenDocument file
/// (P4, P5): title, author, pages, words.
struct DocumentMeta;

impl DocumentMeta {
    fn is_pdf(name: &str) -> bool {
        name.rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
    }

    fn pdf_rows(path: &std::path::Path) -> Vec<Fact> {
        use std::io::Read;
        let Ok(file) = std::fs::File::open(path) else {
            return Vec::new();
        };
        let cap = crate::preview::pdf::MAX_PDF_BYTES as u64;
        let mut bytes = Vec::new();
        if file.take(cap + 1).read_to_end(&mut bytes).is_err() || bytes.len() as u64 > cap {
            return Vec::new();
        }
        // No pdfium, or a password: no section (the Quick Look tab says why).
        crate::preview::pdf::PdfSession::open(&bytes, None)
            .map(|session| {
                crate::preview::pdf::facts_of(&session.info, &session.pages, session.total_pages)
            })
            .unwrap_or_default()
            .into_iter()
            .map(|(label, value)| Fact::new(label, value))
            .collect()
    }
}

impl MetaProvider for DocumentMeta {
    fn id(&self) -> &'static str {
        "document"
    }

    fn applies(&self, request: &MetaRequest) -> bool {
        Self::is_pdf(&request.name) || crate::preview::office::props::is_office_name(&request.name)
    }

    fn rows(&self, request: &MetaRequest) -> Vec<Fact> {
        if Self::is_pdf(&request.name) {
            return Self::pdf_rows(&request.path);
        }
        crate::preview::office::props::facts(&request.path, &request.name)
            .into_iter()
            .map(|(label, value)| Fact::new(label, value))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(&'static str, bool);

    impl MetaProvider for Fixed {
        fn id(&self) -> &'static str {
            self.0
        }
        fn applies(&self, _: &MetaRequest) -> bool {
            self.1
        }
        fn rows(&self, _: &MetaRequest) -> Vec<Fact> {
            vec![Fact::new("a", "b")]
        }
    }

    fn request(name: &str) -> MetaRequest {
        MetaRequest {
            path: PathBuf::from(name),
            name: name.to_owned(),
        }
    }

    #[test]
    fn only_providers_that_apply_are_asked_and_a_repeat_id_replaces() {
        let mut providers = MetaProviders::default();
        providers.0.push(Arc::new(Fixed("media", false)));
        providers.0.push(Arc::new(Fixed("document", true)));
        let got = providers.applying(&request("x"));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id(), "document");
    }

    #[test]
    fn the_media_provider_goes_by_extension_and_never_panics_on_junk_names() {
        let media = MediaMeta;
        assert!(media.applies(&request("clip.MP4")));
        assert!(!media.applies(&request("notes.txt")));
        assert!(!media.applies(&request("")));
        assert!(!media.applies(&request("\u{0}\u{202e}.")));
    }
}
