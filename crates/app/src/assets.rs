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

//! Embedded assets: the icon set, compiled into the binary and served to GPUI by path.
//!
//! GPUI draws an SVG as a mask tinted with the element's text color, so the files use plain
//! black and every icon takes its color from the theme.
#![allow(dead_code)] // Tokens and icons are a fixed vocabulary; some have no user until a later milestone.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

/// Paths of the embedded icons, for `gpui::svg().path(..)`.
pub mod icon {
    /// Navigate back.
    pub const BACK: &str = "icons/back.svg";
    /// Navigate forward.
    pub const FORWARD: &str = "icons/forward.svg";
    /// Breadcrumb separator.
    pub const CHEVRON: &str = "icons/chevron.svg";
    /// List view toggle.
    pub const LIST_VIEW: &str = "icons/list_view.svg";
    /// Icon view toggle.
    pub const ICON_VIEW: &str = "icons/icon_view.svg";
    /// Window minimize.
    pub const MINIMIZE: &str = "icons/minimize.svg";
    /// Window maximize.
    pub const MAXIMIZE: &str = "icons/maximize.svg";
    /// Window restore.
    pub const RESTORE: &str = "icons/restore.svg";
    /// Settings button of the top bar.
    pub const GEAR: &str = "icons/gear.svg";
    /// Keep on top, off.
    pub const PIN: &str = "icons/pin.svg";
    /// Keep on top, on.
    pub const PIN_FILLED: &str = "icons/pin_filled.svg";
    /// Enter full screen.
    pub const EXPAND: &str = "icons/expand.svg";
    /// Leave full screen.
    pub const CONTRACT: &str = "icons/contract.svg";
    /// Window close.
    pub const CLOSE: &str = "icons/close.svg";
    /// New tab.
    pub const PLUS: &str = "icons/plus.svg";
    /// Folder row icon.
    pub const FOLDER: &str = "icons/folder.svg";
    /// File row icon.
    pub const FILE: &str = "icons/file.svg";
    /// Media player: play.
    pub const MEDIA_PLAY: &str = "icons/media_play.svg";
    /// Media player: pause.
    pub const MEDIA_PAUSE: &str = "icons/media_pause.svg";
    /// Media player: volume on.
    pub const MEDIA_VOLUME: &str = "icons/media_volume.svg";
    /// Media player: muted.
    pub const MEDIA_MUTE: &str = "icons/media_mute.svg";
    /// Media player: loop.
    pub const MEDIA_REPEAT: &str = "icons/media_repeat.svg";
    /// Media player: subtitles.
    pub const MEDIA_CC: &str = "icons/media_cc.svg";
    /// PDF viewer: page sidebar toggle.
    pub const PDF_SIDEBAR: &str = "icons/pdf_sidebar.svg";
    /// A thumbnail is being made.
    pub const SPINNER: &str = "icons/spinner.svg";
}

macro_rules! embed {
    ($($name:literal),* $(,)?) => {
        &[$((
            concat!("icons/", $name, ".svg"),
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/icons/", $name, ".svg")) as &[u8],
        )),*]
    };
}

static ICONS: &[(&str, &[u8])] = embed![
    "back",
    "forward",
    "chevron",
    "list_view",
    "icon_view",
    "minimize",
    "maximize",
    "restore",
    "close",
    "plus",
    "gear",
    "pin",
    "pin_filled",
    "expand",
    "contract",
    "folder",
    "file",
    "media_play",
    "media_pause",
    "media_volume",
    "media_mute",
    "media_repeat",
    "media_cc",
    "pdf_sidebar",
    "spinner",
    "kind_application",
    "kind_archive",
    "kind_audio",
    "kind_code",
    "kind_disk_image",
    "kind_document",
    "kind_folder",
    "kind_font",
    "kind_model",
    "kind_movie",
    "kind_other",
    "kind_picture",
];

/// Every embedded icon's asset path, for validating a theme's icon overrides.
pub fn icon_paths() -> impl Iterator<Item = &'static str> {
    ICONS
        .iter()
        .chain(crate::theme::glyphs::ICON_ASSETS)
        .map(|(name, _)| *name)
}

/// Icons the active theme replaces, by asset path. Written by `theme` when a theme is applied.
static OVERRIDES: std::sync::RwLock<Vec<(String, std::sync::Arc<Vec<u8>>)>> =
    std::sync::RwLock::new(Vec::new());

/// Replaces the icon overrides with `icons` (the active theme's).
pub fn set_overrides(icons: &std::collections::BTreeMap<String, std::sync::Arc<Vec<u8>>>) {
    if let Ok(mut slot) = OVERRIDES.write() {
        *slot = icons.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    }
}

/// The asset source handed to `Application::with_assets`. Serves what is compiled in, with the
/// active theme's icon overrides (`x2` 2.1) first.
pub struct Assets;

impl AssetSource for Assets {
    /// An unknown path is `Ok(None)`, not an error.
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Ok(overrides) = OVERRIDES.read()
            && let Some((_, bytes)) = overrides.iter().find(|(name, _)| name == path)
        {
            return Ok(Some(Cow::Owned(bytes.as_ref().clone())));
        }
        Ok(ICONS
            .iter()
            .chain(crate::theme::glyphs::ICON_ASSETS)
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .chain(crate::theme::glyphs::ICON_ASSETS)
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_constant_loads() {
        let all = [
            icon::BACK,
            icon::FORWARD,
            icon::CHEVRON,
            icon::LIST_VIEW,
            icon::ICON_VIEW,
            icon::MINIMIZE,
            icon::MAXIMIZE,
            icon::RESTORE,
            icon::CLOSE,
            icon::PLUS,
            icon::GEAR,
            icon::PIN,
            icon::PIN_FILLED,
            icon::EXPAND,
            icon::CONTRACT,
            icon::FOLDER,
            icon::FILE,
            icon::MEDIA_PLAY,
            icon::MEDIA_PAUSE,
            icon::MEDIA_VOLUME,
            icon::MEDIA_MUTE,
            icon::MEDIA_REPEAT,
            icon::MEDIA_CC,
            icon::PDF_SIDEBAR,
            icon::SPINNER,
        ];
        let glyphs = crate::theme::Glyph::ALL.map(|glyph| glyph.path());
        assert_eq!(all.len() + glyphs.len(), ICONS.len());
        assert!(!crate::theme::glyphs::ICON_ASSETS.is_empty());
        for path in all.into_iter().chain(glyphs) {
            let bytes = Assets.load(path).unwrap().unwrap_or_default();
            assert!(!bytes.is_empty(), "{path} is empty or missing");
            assert!(bytes.starts_with(b"<svg"), "{path} is not an SVG");
        }
    }

    #[test]
    fn unknown_path_is_none() {
        assert!(Assets.load("icons/nope.svg").unwrap().is_none());
        assert!(Assets.load("").unwrap().is_none());
    }

    #[test]
    fn list_returns_icons() {
        assert_eq!(
            Assets.list("icons/").unwrap().len(),
            ICONS.len() + crate::theme::glyphs::ICON_ASSETS.len()
        );
        assert!(Assets.list("fonts/").unwrap().is_empty());
    }
}
