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

//! The Windows shell, behind safe functions (spec x1 §6.6, decision X6). All COM and its `unsafe`
//! live here; other modules call only these functions.
//!
//! Every function blocks. Callers run them on the background executor, except `share`,
//! `open_with` and `drag_out`, which need the UI thread and return quickly. COM is initialised per
//! thread inside the module. Off Windows each returns its empty value (`Vec::new()`, `None`,
//! `false`, `DragOutcome::Cancelled`) unless noted.
//!
//! Stubs for now: lane W fills `quick_access`, `known_folder`, `icon` and `thumbnail` in W3 and
//! `share`, `open_with`, `set_wallpaper` and `drag_out` in W7. The signatures are fixed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{RenderImage, Window};

/// A place the shell knows about: one of Explorer's pinned folders, say.
#[derive(Clone)]
pub struct ShellPlace {
    pub name: String,
    pub path: PathBuf,
    pub icon: Option<Arc<RenderImage>>,
}

/// What the drop target did with an OLE drag that left the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragOutcome {
    Copied,
    Moved,
    Linked,
    /// Dropped nowhere, refused, or not supported on this platform.
    Cancelled,
}

/// Explorer's pinned folders (Quick access), in Explorer's order.
pub fn quick_access() -> Vec<ShellPlace> {
    #[cfg(windows)]
    return win::quick_access();
    #[cfg(not(windows))]
    Vec::new()
}

/// A known folder by `shell:` name (`"shell:Downloads"`) or `KNOWNFOLDERID` string.
pub fn known_folder(id: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    return win::known_folder(id);
    #[cfg(not(windows))]
    {
        let _ = id;
        None
    }
}

/// An icon at `edge` pixels from a resource (`"C:\x.dll,-12"`) or a file path.
pub fn icon(resource: &str, edge: u32) -> Option<image::RgbaImage> {
    #[cfg(windows)]
    return win::icon(resource, edge.clamp(1, 256));
    #[cfg(not(windows))]
    {
        let _ = (resource, edge);
        None
    }
}

/// The shell's thumbnail for a host file, at most `edge` pixels on its long side.
pub fn thumbnail(path: &Path, edge: u32) -> Option<image::RgbaImage> {
    #[cfg(windows)]
    return win::thumbnail(path, edge.clamp(1, 1024));
    #[cfg(not(windows))]
    {
        let _ = (path, edge);
        None
    }
}

/// Opens the system share sheet for `paths`. False when it could not be shown.
pub fn share(window: &Window, paths: &[PathBuf]) -> bool {
    let _ = (window, paths);
    false
}

/// Opens the system "Open with" chooser for `path`. False when it could not be shown.
pub fn open_with(window: &Window, path: &Path) -> bool {
    let _ = (window, path);
    false
}

/// Sets the desktop background to the image at `path`.
pub fn set_wallpaper(path: &Path) -> std::io::Result<()> {
    let _ = path;
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "setting the wallpaper is not built yet",
    ))
}

/// Starts an OLE drag of `paths` to other apps and waits for the drop.
pub fn drag_out(window: &Window, paths: &[PathBuf]) -> DragOutcome {
    let _ = (window, paths);
    DragOutcome::Cancelled
}

/// Largest bitmap edge accepted from the shell.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_EDGE: i64 = 4096;

/// Expands `%NAME%` against the environment. An unknown name or a lone `%` stays as written.
#[cfg_attr(not(windows), allow(dead_code))]
fn expand_env(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => match std::env::var(&after[..end]) {
                Ok(value) => {
                    out.push_str(&value);
                    rest = &after[end + 1..];
                }
                Err(_) => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Trims whitespace and one pair of quotes from a path, then expands `%VAR%`. `None` for an
/// empty path, an unbalanced quote, or a quote left inside.
#[cfg_attr(not(windows), allow(dead_code))]
fn clean_path(text: &str) -> Option<String> {
    let text = text.trim();
    let inner = if let Some(rest) = text.strip_prefix('"') {
        rest.strip_suffix('"')?
    } else {
        text
    };
    let inner = inner.trim();
    if inner.is_empty() || inner.contains('"') || inner.contains('\0') {
        return None;
    }
    Some(expand_env(inner))
}

/// Splits an icon resource such as `C:\x.dll,-12` or `"%SystemRoot%\System32\shell32.dll", 3`
/// into the file and the icon index. `None` when there is no comma, the index is not a 32-bit
/// integer, or the path is empty or malformed; the caller then treats the text as a plain path.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_resource(resource: &str) -> Option<(PathBuf, i32)> {
    let (path, index) = resource.rsplit_once(',')?;
    let index: i32 = index.trim().parse().ok()?;
    Some((PathBuf::from(clean_path(path)?), index))
}

/// Turns the bytes of a 32-bit BGRA bitmap with premultiplied alpha into straight RGBA. When
/// every alpha byte is zero the bitmap carried no alpha at all, so it becomes opaque. `None`
/// when the size is not positive, exceeds [`MAX_EDGE`], or `bgra` is not exactly `w * h * 4`.
#[cfg_attr(not(windows), allow(dead_code))]
fn bgra_premultiplied_to_rgba(bgra: &[u8], width: i64, height: i64) -> Option<image::RgbaImage> {
    if width <= 0 || height <= 0 || width > MAX_EDGE || height > MAX_EDGE {
        return None;
    }
    let len = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(4)?;
    if bgra.len() != len {
        return None;
    }
    let opaque = bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 0);
    let mut out = Vec::with_capacity(len);
    for px in bgra.as_chunks::<4>().0 {
        let a = u32::from(px[3]);
        if opaque {
            out.extend_from_slice(&[px[2], px[1], px[0], 255]);
        } else if a == 0 || a == 255 {
            out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        } else {
            let un = |c: u8| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8;
            out.extend_from_slice(&[un(px[2]), un(px[1]), un(px[0]), px[3]]);
        }
    }
    image::RgbaImage::from_raw(u32::try_from(width).ok()?, u32::try_from(height).ok()?, out)
}

/// Shrinks `img` to at most `edge` on its long side, keeping the aspect.
#[cfg_attr(not(windows), allow(dead_code))]
fn fit(img: image::RgbaImage, edge: u32) -> image::RgbaImage {
    let (w, h) = (img.width(), img.height());
    let long = w.max(h);
    if long <= edge || long == 0 {
        return img;
    }
    let scale = |side: u32| {
        ((u64::from(side) * u64::from(edge) + u64::from(long) / 2) / u64::from(long)).max(1) as u32
    };
    image::imageops::resize(
        &img,
        scale(w),
        scale(h),
        image::imageops::FilterType::Triangle,
    )
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use gpui::RenderImage;
    use windows::Win32::Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE, SIZE};
    use windows::Win32::Graphics::Gdi::{
        BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
        GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
    };
    use windows::Win32::System::Com::{
        CLSIDFromString, COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
        IBindCtx,
    };
    use windows::Win32::System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER};
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, IShellItemImageFactory,
        KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHDefExtractIconW, SHGetKnownFolderPath,
        SIGDN, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY, SIIGBF, SIIGBF_BIGGERSIZEOK,
        SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
    use windows::core::{GUID, Interface, PCWSTR, PWSTR};

    use super::{ShellPlace, bgra_premultiplied_to_rgba, clean_path, fit, parse_resource};

    /// Quick access (Home) namespace.
    const QUICK_ACCESS: &str = "shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}";
    /// Items read from the Quick access enumeration at most.
    const MAX_PLACES: usize = 256;
    /// `System.Home.IsPinned`, defined here to avoid the EnhancedStorage feature.
    const PKEY_HOME_IS_PINNED: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x30c8eef4_a832_41e2_ab32_e3c3ca28fd29),
        pid: 4,
    };

    /// COM initialisation of one thread, undone when the thread exits.
    struct ComGuard {
        uninit: bool,
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.uninit {
                // SAFETY: balances the successful `CoInitializeEx` this guard made on this same
                // thread (thread-local drop runs on the owning thread).
                unsafe { CoUninitialize() };
            }
        }
    }

    thread_local! {
        static COM: ComGuard = {
            // SAFETY: plain call with no pointers; the apartment is per thread and this runs
            // once per thread.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            // RPC_E_CHANGED_MODE: COM is already up in the other mode; use it, never undo it.
            ComGuard { uninit: hr.is_ok() && hr != RPC_E_CHANGED_MODE }
        };
    }

    fn ensure_com() {
        // `try_with` fails only while the thread is shutting down; then there is nothing to do.
        let _ = COM.try_with(|_| ());
    }

    /// A `PWSTR` the shell allocated, freed with `CoTaskMemFree`.
    struct CoString(PWSTR);

    impl CoString {
        fn to_path(&self) -> Option<PathBuf> {
            if self.0.is_null() {
                return None;
            }
            // SAFETY: the shell returned a valid NUL-terminated string that this guard owns and
            // frees only in `drop`, so it is alive for this borrow.
            let wide = unsafe { self.0.as_wide() };
            if wide.is_empty() {
                return None;
            }
            Some(PathBuf::from(OsString::from_wide(wide)))
        }

        fn to_text(&self) -> Option<String> {
            self.to_path()?.into_os_string().into_string().ok()
        }
    }

    impl Drop for CoString {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the pointer came from a shell call documented to need `CoTaskMemFree`
                // and is freed exactly once, here.
                unsafe { CoTaskMemFree(Some(self.0.0 as *const _)) };
            }
        }
    }

    /// A GDI bitmap, deleted on drop.
    struct Bitmap(HBITMAP);

    impl Drop for Bitmap {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: this guard owns the bitmap and deletes it once; it is not selected
                // into any DC.
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(self.0.0));
                }
            }
        }
    }

    /// An icon handle, destroyed on drop.
    struct Icon(HICON);

    impl Drop for Icon {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: this guard owns an icon created by the shell for us and destroys it
                // once.
                unsafe {
                    let _ = DestroyIcon(self.0);
                }
            }
        }
    }

    fn wide(text: &str) -> Option<Vec<u16>> {
        if text.contains('\0') {
            return None;
        }
        Some(text.encode_utf16().chain(std::iter::once(0)).collect())
    }

    fn item_from(text: &str) -> Option<IShellItem> {
        ensure_com();
        let wide = wide(text)?;
        // SAFETY: `wide` is NUL-terminated and outlives the call; no bind context is passed.
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>).ok() }
    }

    fn fs_path(item: &IShellItem) -> Option<PathBuf> {
        // SAFETY: plain COM call on a live item; the result is owned by `CoString`.
        let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?;
        CoString(name).to_path()
    }

    fn display_name(item: &IShellItem, kind: SIGDN) -> Option<String> {
        // SAFETY: as in `fs_path`.
        let name = unsafe { item.GetDisplayName(kind) }.ok()?;
        CoString(name).to_text()
    }

    pub(super) fn known_folder(id: &str) -> Option<PathBuf> {
        ensure_com();
        let id = id.trim();
        if id.starts_with('{') {
            let wide = wide(id)?;
            // SAFETY: `wide` is NUL-terminated and outlives both calls; the returned string is
            // owned by `CoString`; `guid` is a local the call reads.
            let path = unsafe {
                let guid = CLSIDFromString(PCWSTR(wide.as_ptr())).ok()?;
                SHGetKnownFolderPath(&guid, KF_FLAG_DEFAULT, None).ok()?
            };
            return CoString(path).to_path();
        }
        fs_path(&item_from(id)?)
    }

    pub(super) fn quick_access() -> Vec<ShellPlace> {
        let Some(root) = item_from(QUICK_ACCESS) else {
            return Vec::new();
        };
        // SAFETY: plain COM call on a live item with no bind context; the GUID is a constant.
        let bound =
            unsafe { root.BindToHandler::<_, IEnumShellItems>(None::<&IBindCtx>, &BHID_EnumItems) };
        let Ok(items) = bound else {
            return Vec::new();
        };
        // Each place with whether it is pinned; `None` when the property cannot be read.
        let mut found: Vec<(ShellPlace, Option<bool>)> = Vec::new();
        for _ in 0..MAX_PLACES {
            let mut slot = [None::<IShellItem>];
            let mut fetched = 0u32;
            // SAFETY: `slot` holds one slot and `fetched` is a live local, as `Next` requires.
            let step = unsafe { items.Next(&mut slot, Some(&mut fetched)) };
            let ([Some(item)], Ok(()), 1) = (&slot, step, fetched) else {
                break;
            };
            let want = SFGAO_FOLDER | SFGAO_FILESYSTEM;
            // SAFETY: plain COM call on a live item.
            let attrs = unsafe { item.GetAttributes(want) };
            if !matches!(attrs, Ok(a) if a.0 & want.0 == want.0) {
                continue;
            }
            let (Some(path), Some(name)) = (fs_path(item), display_name(item, SIGDN_NORMALDISPLAY))
            else {
                continue;
            };
            let pinned = item.cast::<IShellItem2>().ok().and_then(|item2| {
                // SAFETY: `PKEY_HOME_IS_PINNED` is a live constant the call reads.
                unsafe { item2.GetBool(&PKEY_HOME_IS_PINNED) }
                    .ok()
                    .map(|b| b.as_bool())
            });
            let icon = path
                .to_str()
                .and_then(|p| icon(p, 16))
                .and_then(render_image);
            found.push((ShellPlace { name, path, icon }, pinned));
        }
        // Keep only pinned folders when the build tells pinned-ness; otherwise all of them.
        let known = found.iter().any(|(_, pinned)| pinned.is_some());
        found
            .into_iter()
            .filter(|(_, pinned)| !known || *pinned == Some(true))
            .map(|(place, _)| place)
            .collect()
    }

    /// Mirrors `state::thumbnails::render_image`: GPUI draws BGRA.
    fn render_image(small: image::RgbaImage) -> Option<Arc<RenderImage>> {
        let (width, height) = (small.width(), small.height());
        let mut pixels = small.into_raw();
        for pixel in pixels.as_chunks_mut::<4>().0.iter_mut() {
            pixel.swap(0, 2);
        }
        let buffer = image::RgbaImage::from_raw(width, height, pixels)?;
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
    }

    pub(super) fn icon(resource: &str, edge: u32) -> Option<image::RgbaImage> {
        ensure_com();
        let img = match parse_resource(resource) {
            Some((path, index)) => extract_icon(&path, index, edge)?,
            None => shell_image(&clean_path(resource)?, edge, SIIGBF_ICONONLY)?,
        };
        Some(fit(img, edge))
    }

    pub(super) fn thumbnail(path: &Path, edge: u32) -> Option<image::RgbaImage> {
        ensure_com();
        let img = shell_image(
            path.to_str()?,
            edge,
            SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
        )?;
        Some(fit(img, edge))
    }

    fn shell_image(path: &str, edge: u32, flags: SIIGBF) -> Option<image::RgbaImage> {
        let item = item_from(path)?;
        let factory = item.cast::<IShellItemImageFactory>().ok()?;
        let side = i32::try_from(edge).ok()?;
        let size = SIZE { cx: side, cy: side };
        // SAFETY: plain COM call on a live factory; the returned bitmap is owned by `Bitmap`.
        let bitmap = Bitmap(unsafe { factory.GetImage(size, flags) }.ok()?);
        hbitmap_to_rgba(bitmap.0)
    }

    fn extract_icon(path: &Path, index: i32, edge: u32) -> Option<image::RgbaImage> {
        let mut file: Vec<u16> = path.as_os_str().encode_wide().collect();
        if file.contains(&0) {
            return None;
        }
        file.push(0);
        let mut large = HICON::default();
        // SAFETY: `file` is NUL-terminated and outlives the call; `large` is a live local that
        // receives the icon, which `Icon` then owns. The low word of the size is the large size.
        let hr = unsafe {
            SHDefExtractIconW(
                PCWSTR(file.as_ptr()),
                index,
                0,
                Some(&mut large),
                None,
                edge,
            )
        };
        let icon = Icon(large);
        if hr.is_err() || icon.0.is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        // SAFETY: `icon.0` is a live icon and `info` a live local the call fills.
        unsafe { GetIconInfo(icon.0, &mut info) }.ok()?;
        // Both bitmaps in `info` are ours to delete.
        let color = Bitmap(info.hbmColor);
        let _mask = Bitmap(info.hbmMask);
        hbitmap_to_rgba(color.0)
    }

    /// Reads a shell or icon bitmap as straight RGBA. Does not free `hbitmap`.
    fn hbitmap_to_rgba(hbitmap: HBITMAP) -> Option<image::RgbaImage> {
        if hbitmap.is_invalid() {
            return None;
        }
        let mut bm = BITMAP::default();
        // SAFETY: `bm` is a live BITMAP and the size passed is its size.
        let got = unsafe {
            GetObjectW(
                HGDIOBJ(hbitmap.0),
                size_of::<BITMAP>() as i32,
                Some((&raw mut bm).cast()),
            )
        };
        if got == 0 {
            return None;
        }
        let (width, height) = (i64::from(bm.bmWidth), i64::from(bm.bmHeight));
        if width <= 0 || height <= 0 || width > super::MAX_EDGE || height > super::MAX_EDGE {
            return None;
        }
        let len = usize::try_from(width)
            .ok()?
            .checked_mul(usize::try_from(height).ok()?)?
            .checked_mul(4)?;
        let mut buf = vec![0u8; len];
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bm.bmWidth,
                // Negative height: top-down rows.
                biHeight: -bm.bmHeight,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: the screen DC is released below on every path after this call.
        let dc = unsafe { GetDC(None) };
        if dc.is_invalid() {
            return None;
        }
        // SAFETY: `buf` holds exactly width * height * 4 bytes, the size a 32 bpp top-down DIB
        // of these dimensions needs; `info` is a fully initialised header; `hbitmap` is live and
        // not selected into a DC.
        let lines = unsafe {
            GetDIBits(
                dc,
                hbitmap,
                0,
                bm.bmHeight as u32,
                Some(buf.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            )
        };
        // SAFETY: `dc` came from `GetDC(None)` above and is released once.
        unsafe { ReleaseDC(None, dc) };
        if lines == 0 {
            return None;
        }
        bgra_premultiplied_to_rgba(&buf, width, height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_resource_cases() {
        assert_eq!(
            parse_resource(r"C:\x.dll,-12"),
            Some((PathBuf::from(r"C:\x.dll"), -12))
        );
        assert_eq!(
            parse_resource(r#" "C:\a b\x.dll" , 3 "#),
            Some((PathBuf::from(r"C:\a b\x.dll"), 3))
        );
        assert_eq!(parse_resource(r"C:\plain.png"), None);
        // Hostile input.
        assert_eq!(parse_resource(""), None);
        assert_eq!(parse_resource(","), None);
        assert_eq!(parse_resource(",x"), None);
        assert_eq!(parse_resource(",5"), None);
        assert_eq!(parse_resource(r"C:\x.dll,99999999999999"), None);
        assert_eq!(parse_resource(r#""C:\x.dll,1"#), None);
        assert_eq!(parse_resource(r#"C:\x.dll",1"#), None);
        assert_eq!(parse_resource("a\0b,1"), None);
    }

    #[test]
    fn parse_resource_expands_environment() {
        let path = std::env::var("PATH").unwrap_or_default();
        if !path.is_empty() && !path.contains('%') {
            let (got, index) = parse_resource("%PATH%,7").expect("parses");
            assert_eq!(got, PathBuf::from(path));
            assert_eq!(index, 7);
        }
        assert_eq!(expand_env("%NO_SUCH_VAR_XYZ%"), "%NO_SUCH_VAR_XYZ%");
        assert_eq!(expand_env("50%"), "50%");
    }

    #[test]
    fn premultiplied_bgra_to_rgba() {
        // Half-transparent red, premultiplied: R=64 A=128 becomes R about 127.
        let img = bgra_premultiplied_to_rgba(&[0, 0, 64, 128, 1, 2, 3, 255], 2, 1).expect("ok");
        assert_eq!(img.get_pixel(0, 0).0, [128, 0, 0, 128]);
        assert_eq!(img.get_pixel(1, 0).0, [3, 2, 1, 255]);
        // No alpha anywhere: opaque.
        let img = bgra_premultiplied_to_rgba(&[10, 20, 30, 0, 40, 50, 60, 0], 2, 1).expect("ok");
        assert_eq!(img.get_pixel(0, 0).0, [30, 20, 10, 255]);
        // A fully transparent pixel among visible ones stays transparent.
        let img = bgra_premultiplied_to_rgba(&[9, 9, 9, 0, 0, 0, 0, 255], 2, 1).expect("ok");
        assert_eq!(img.get_pixel(0, 0).0[3], 0);
        // Short, long and out-of-range inputs.
        assert!(bgra_premultiplied_to_rgba(&[0; 7], 2, 1).is_none());
        assert!(bgra_premultiplied_to_rgba(&[0; 12], 2, 1).is_none());
        assert!(bgra_premultiplied_to_rgba(&[], 0, 1).is_none());
        assert!(bgra_premultiplied_to_rgba(&[], 5000, 1).is_none());
        assert!(bgra_premultiplied_to_rgba(&[], -1, 1).is_none());
    }

    #[test]
    fn fit_keeps_aspect() {
        let small = fit(image::RgbaImage::new(200, 100), 50);
        assert_eq!((small.width(), small.height()), (50, 25));
        let same = fit(image::RgbaImage::new(10, 10), 50);
        assert_eq!((same.width(), same.height()), (10, 10));
    }

    #[cfg(windows)]
    #[test]
    fn live_shell_calls() {
        let downloads = known_folder("shell:Downloads").expect("Downloads known");
        assert!(downloads.is_dir(), "{downloads:?}");
        assert!(known_folder("shell:NoSuchFolderXyz").is_none());
        assert!(known_folder("{00000000-0000-0000-0000-000000000000}").is_none());

        let dir = std::env::temp_dir().join(format!("disk-atlas-shell-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let png = dir.join("t.png");
        image::RgbaImage::from_pixel(300, 150, image::Rgba([200, 30, 30, 255]))
            .save(&png)
            .expect("write png");
        // The shell may have no thumbnail in a bare test environment; then only "no panic".
        if let Some(thumb) = thumbnail(&png, 64) {
            assert!(thumb.width().max(thumb.height()) <= 64);
        }
        assert!(thumbnail(&dir.join("missing.png"), 64).is_none());
        let _ = icon(r"%SystemRoot%\System32\shell32.dll,3", 32);
        let _ = quick_access();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What the shell gives on this machine. `cargo test -p disk-atlas shell_live_report -- --ignored --nocapture`
    #[cfg(windows)]
    #[test]
    #[ignore]
    #[allow(clippy::print_stderr)]
    fn shell_live_report() {
        for place in quick_access() {
            eprintln!(
                "quick access: {} = {} icon={}",
                place.name,
                place.path.display(),
                place.icon.is_some()
            );
        }
        eprintln!("downloads: {:?}", known_folder("shell:Downloads"));
        eprintln!(
            "documents guid: {:?}",
            known_folder("{FDD39AD0-238F-46AF-ADB4-6C85480369C7}")
        );
        let dims = |i: Option<image::RgbaImage>| i.map(|i| (i.width(), i.height()));
        eprintln!(
            "icon shell32,3: {:?}",
            dims(icon(r"%SystemRoot%\System32\shell32.dll,3", 32))
        );
        eprintln!(
            "icon file: {:?}",
            dims(icon(r"C:\Windows\explorer.exe", 48))
        );
        let png = std::env::temp_dir().join("disk-atlas-shell-live.png");
        let _ = image::RgbaImage::from_pixel(640, 320, image::Rgba([200, 30, 30, 255])).save(&png);
        eprintln!("thumbnail png: {:?}", dims(thumbnail(&png, 128)));
    }
}
