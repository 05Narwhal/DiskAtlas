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

//! The twelve kind glyphs of the legend (`ui-design.md` 1.7): one 16 px stroke icon per kind, and
//! the map from the engine's kind class to a glyph.

use disk_atlas_lib::search::kind::KindClass;

/// One glyph of the legend of kinds. Each has an embedded SVG (see [`Glyph::path`]) and a tint in
/// `Colors` (see `Colors::tint`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Glyph {
    Folder,
    Document,
    Picture,
    Audio,
    Movie,
    Code,
    Archive,
    Application,
    Model3d,
    Font,
    DiskImage,
    Other,
}

impl Glyph {
    /// Every glyph, in the order of the token board's table.
    pub const ALL: [Glyph; 12] = [
        Glyph::Folder,
        Glyph::Document,
        Glyph::Picture,
        Glyph::Audio,
        Glyph::Movie,
        Glyph::Code,
        Glyph::Archive,
        Glyph::Application,
        Glyph::Model3d,
        Glyph::Font,
        Glyph::DiskImage,
        Glyph::Other,
    ];

    /// The glyph for a kind class.
    pub const fn from_class(class: KindClass) -> Self {
        match class {
            KindClass::Other => Glyph::Other,
            KindClass::Folder => Glyph::Folder,
            KindClass::Document => Glyph::Document,
            KindClass::Image => Glyph::Picture,
            KindClass::Audio => Glyph::Audio,
            KindClass::Video => Glyph::Movie,
            KindClass::Archive => Glyph::Archive,
            KindClass::Application => Glyph::Application,
            KindClass::Code => Glyph::Code,
            KindClass::DiskImage => Glyph::DiskImage,
            KindClass::Font => Glyph::Font,
            KindClass::Model => Glyph::Model3d,
        }
    }

    /// Path of the embedded SVG, for `gpui::svg().path(..)`.
    pub const fn path(self) -> &'static str {
        match self {
            Glyph::Folder => "icons/kind_folder.svg",
            Glyph::Document => "icons/kind_document.svg",
            Glyph::Picture => "icons/kind_picture.svg",
            Glyph::Audio => "icons/kind_audio.svg",
            Glyph::Movie => "icons/kind_movie.svg",
            Glyph::Code => "icons/kind_code.svg",
            Glyph::Archive => "icons/kind_archive.svg",
            Glyph::Application => "icons/kind_application.svg",
            Glyph::Model3d => "icons/kind_model.svg",
            Glyph::Font => "icons/kind_font.svg",
            Glyph::DiskImage => "icons/kind_disk_image.svg",
            Glyph::Other => "icons/kind_other.svg",
        }
    }

    /// The kind's name, as the legend shows it.
    pub const fn label(self) -> &'static str {
        match self {
            Glyph::Folder => "Folder",
            Glyph::Document => "Document",
            Glyph::Picture => "Picture",
            Glyph::Audio => "Audio",
            Glyph::Movie => "Movie",
            Glyph::Code => "Code and data",
            Glyph::Archive => "Archive",
            Glyph::Application => "Application",
            Glyph::Model3d => "3D model",
            Glyph::Font => "Font",
            Glyph::DiskImage => "Disk image",
            Glyph::Other => "Other",
        }
    }
}

impl From<KindClass> for Glyph {
    fn from(class: KindClass) -> Self {
        Glyph::from_class(class)
    }
}

/// Defines [`Icon`] and the embedded files of the UI icon set (`assets/icons/ui_*.svg`): one 16 px
/// grid, 1.4 px round strokes, like the kind glyphs above. One name per icon, here and nowhere else.
macro_rules! ui_icons {
    ($($variant:ident => $file:literal,)*) => {
        /// An icon of the UI set (menus, command bar, sidebar, window controls).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($variant,)*
        }

        impl Icon {
            /// Every icon.
            pub const ALL: &'static [Icon] = &[$(Icon::$variant,)*];

            /// Path of the embedded SVG, for `gpui::svg().path(..)`.
            pub const fn path(self) -> &'static str {
                match self {
                    $(Icon::$variant => concat!("icons/ui_", $file, ".svg"),)*
                }
            }
        }

        /// The embedded files, served by `assets::Assets`.
        pub static ICON_ASSETS: &[(&str, &[u8])] = &[$((
            concat!("icons/ui_", $file, ".svg"),
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/icons/ui_", $file, ".svg")) as &[u8],
        ),)*];
    };
}

ui_icons! {
    Back => "back",
    Eye => "eye",
    EyeOff => "eye_off",
    Forward => "forward",
    Grip => "grip",
    SpaceMap => "space_map",
    Terminal => "terminal",
    Camera => "camera",
    DiskExternal => "disk_external",
    DiskImage => "disk_image",
    DiskInternal => "disk_internal",
    FolderPin => "folder_pin",
    Music => "music",
    Network => "network",
    Optical => "optical",
    Phone => "phone",
    Pictures => "pictures",
    RecycleBin => "recycle_bin",
    RecycleBinFull => "recycle_bin_full",
    SdCard => "sd_card",
    UsbStick => "usb_stick",
    Videos => "videos",
    Check => "check",
    ChevronDown => "chevron_down",
    ChevronUp => "chevron_up",
    CloseSmall => "close_small",
    Cloud => "cloud",
    Compress => "compress",
    Copy => "copy",
    CopyPath => "copy_path",
    CopyTo => "copy_to",
    Cut => "cut",
    Delete => "delete",
    Desktop => "desktop",
    Documents => "documents",
    Downloads => "downloads",
    Drive => "drive",
    Eject => "eject",
    Filter => "filter",
    FolderOpen => "folder_open",
    Fullscreen => "fullscreen",
    FullscreenExit => "fullscreen_exit",
    Home => "home",
    Label => "label",
    More => "more",
    MoveTo => "move_to",
    NewFile => "new_file",
    NewFolder => "new_folder",
    NewWindow => "new_window",
    Open => "open",
    OpenWith => "open_with",
    Palette => "palette",
    Paste => "paste",
    Pin => "pin",
    Plus => "plus",
    Properties => "properties",
    QuickLook => "quick_look",
    Redo => "redo",
    Refresh => "refresh",
    Rename => "rename",
    RestoreDeleted => "restore_deleted",
    RotateLeft => "rotate_left",
    RotateRight => "rotate_right",
    Search => "search",
    SelectAll => "select_all",
    Settings => "settings",
    Share => "share",
    Sidebar => "sidebar",
    Sort => "sort",
    Star => "star",
    Undo => "undo",
    Unpin => "unpin",
    Up => "up",
    Wallpaper => "wallpaper",
    Warning => "warning",
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;
    use gpui::AssetSource;
    use std::collections::HashSet;

    #[test]
    fn every_kind_class_maps_to_its_own_glyph() {
        let used: HashSet<Glyph> = KindClass::ALL
            .iter()
            .map(|c| Glyph::from_class(*c))
            .collect();
        // Twelve classes, twelve glyphs.
        assert_eq!(used.len(), KindClass::ALL.len());
        assert!(used.contains(&Glyph::Model3d));
    }

    #[test]
    fn every_glyph_asset_exists_and_is_well_formed() {
        let mut paths = HashSet::new();
        for glyph in Glyph::ALL {
            assert!(paths.insert(glyph.path()), "{glyph:?} shares a path");
            let bytes = Assets
                .load(glyph.path())
                .unwrap()
                .unwrap_or_else(|| panic!("{} is not embedded", glyph.path()));
            let text = std::str::from_utf8(&bytes).expect("utf-8 svg");
            assert!(text.starts_with("<svg"), "{} is not an SVG", glyph.path());
            assert!(text.ends_with("</svg>"), "{} is not closed", glyph.path());
            assert!(text.contains(r#"viewBox="0 0 16 16""#));
            assert!(text.contains(r#"stroke-width="1.4""#));
            // Balanced quotes and angle brackets: a cheap well-formedness check.
            assert_eq!(text.matches('"').count() % 2, 0, "{}", glyph.path());
            assert_eq!(text.matches('<').count(), text.matches('>').count());
            // Every shape is a stroke; none is filled with a color.
            assert!(!text.contains("fill=\"#"), "{} has a fill", glyph.path());
        }
        assert_eq!(paths.len(), 12);
    }

    #[test]
    fn every_ui_icon_is_embedded_once_and_well_formed() {
        let mut paths = HashSet::new();
        for icon in Icon::ALL {
            assert!(paths.insert(icon.path()), "{icon:?} shares a path");
            let bytes = Assets.load(icon.path()).unwrap().expect("embedded");
            let text = std::str::from_utf8(&bytes).expect("utf-8 svg");
            assert!(text.starts_with("<svg") && text.ends_with("</svg>"));
            assert!(text.contains(r#"viewBox="0 0 16 16""#));
            assert!(text.contains(r#"stroke-width="1.4""#));
            assert!(!text.contains("fill=\"#") || text.contains(r#"fill="none""#));
        }
        assert_eq!(ICON_ASSETS.len(), Icon::ALL.len());
    }

    #[test]
    fn labels_are_distinct() {
        let labels: HashSet<_> = Glyph::ALL.iter().map(|g| g.label()).collect();
        assert_eq!(labels.len(), 12);
    }
}
