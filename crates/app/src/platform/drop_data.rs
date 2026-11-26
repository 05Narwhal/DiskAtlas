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

//! The drag-out data object, made safe to drop on a Disk Atlas window (x8 A2c).
//!
//! GPUI 0.2.2's `DragEnter` (`platform/windows/window.rs`) reads CF_HDROP as
//! `*(medium.u.hGlobal.0 as *mut HDROP)`: it dereferences the HGLOBAL as a pointer. A drop
//! from another process arrives through OLE's marshalling as a `GMEM_MOVEABLE` block, whose
//! handle points at the block's data pointer, so the read lands on the file list by accident.
//! A drop from this process gets the shell data object's own fixed block, whose first bytes are
//! not a pointer, and the app crashes in `DragQueryFileW` (spec x8 §3, A2b crash line).
//!
//! [`movable_hdrop`] wraps the shell data object and hands out every CF_HDROP as a fresh
//! `GMEM_MOVEABLE` copy, the shape GPUI reads correctly and every other target reads as usual
//! (`GlobalLock` takes either kind). Everything else goes to the shell object unchanged.

// The whole module is COM and global-memory FFI; every block carries its SAFETY note.
#![allow(unsafe_code)]

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{E_OUTOFMEMORY, E_UNEXPECTED, GlobalFree, HGLOBAL};
use windows::Win32::System::Com::{
    FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA,
    STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
use windows::core::{BOOL, HRESULT, Ref, Result, implement};

/// `inner` with its CF_HDROP handed out in a movable block.
pub fn movable_hdrop(inner: IDataObject) -> IDataObject {
    MovableHdrop { inner }.into()
}

#[implement(IDataObject)]
struct MovableHdrop {
    inner: IDataObject,
}

/// True for a request for the file list in global memory.
fn asks_for_hdrop(format: *const FORMATETC) -> bool {
    // SAFETY: OLE passes a valid FORMATETC or null; `as_ref` handles null.
    let Some(format) = (unsafe { format.as_ref() }) else {
        return false;
    };
    format.cfFormat == CF_HDROP.0 && format.tymed & TYMED_HGLOBAL.0 as u32 != 0
}

/// A `GMEM_MOVEABLE` copy of `source`'s bytes; the caller owns it.
///
/// # Safety
/// `source` must be a live global memory handle (fixed or movable).
unsafe fn movable_copy(source: HGLOBAL) -> Result<HGLOBAL> {
    // SAFETY: for the whole body: `source` is live (the caller's contract); each lock is
    // matched by an unlock before return; the copy writes `size` bytes into a new block of
    // `size` bytes and reads `size` bytes from a block `GlobalSize` reports that large.
    unsafe {
        let size = GlobalSize(source);
        if size == 0 {
            return Err(E_UNEXPECTED.into());
        }
        let from = GlobalLock(source);
        if from.is_null() {
            return Err(E_UNEXPECTED.into());
        }
        let target = match GlobalAlloc(GMEM_MOVEABLE, size) {
            Ok(target) => target,
            Err(err) => {
                let _ = GlobalUnlock(source);
                return Err(err);
            }
        };
        let to = GlobalLock(target);
        if to.is_null() {
            let _ = GlobalUnlock(source);
            let _ = GlobalFree(Some(target));
            return Err(E_OUTOFMEMORY.into());
        }
        std::ptr::copy_nonoverlapping(from.cast::<u8>(), to.cast::<u8>(), size);
        // `GlobalUnlock` reports an "error" with code 0 when the lock count reaches zero.
        let _ = GlobalUnlock(target);
        let _ = GlobalUnlock(source);
        Ok(target)
    }
}

impl IDataObject_Impl for MovableHdrop_Impl {
    fn GetData(&self, format: *const FORMATETC) -> Result<STGMEDIUM> {
        // SAFETY: forwards OLE's own argument to the wrapped object.
        let mut medium = unsafe { self.inner.GetData(format) }?;
        if !asks_for_hdrop(format) || medium.tymed != TYMED_HGLOBAL.0 as u32 {
            return Ok(medium);
        }
        // SAFETY: `medium` holds a live HGLOBAL (its tymed says so); it is released after the
        // copy whatever the copy's result, and the copy is a new block the caller will own.
        let copied = unsafe { movable_copy(medium.u.hGlobal) };
        // SAFETY: `medium` came from `GetData` above and is released exactly once.
        unsafe { ReleaseStgMedium(&mut medium) };
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: copied? },
            // No release object: the receiver frees the block with `GlobalFree`.
            pUnkForRelease: ManuallyDrop::new(None),
        })
    }

    fn GetDataHere(&self, format: *const FORMATETC, medium: *mut STGMEDIUM) -> Result<()> {
        // SAFETY: forwards OLE's own arguments.
        unsafe { self.inner.GetDataHere(format, medium) }
    }

    fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
        // SAFETY: forwards OLE's own argument.
        unsafe { self.inner.QueryGetData(format) }
    }

    fn GetCanonicalFormatEtc(&self, format: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        // SAFETY: forwards OLE's own arguments.
        unsafe { self.inner.GetCanonicalFormatEtc(format, out) }
    }

    fn SetData(
        &self,
        format: *const FORMATETC,
        medium: *const STGMEDIUM,
        release: BOOL,
    ) -> Result<()> {
        // SAFETY: forwards OLE's own arguments; ownership of the medium passes on with
        // `release` exactly as the caller gave it. The shell's drag image and the target's
        // "performed drop effect" arrive here.
        unsafe { self.inner.SetData(format, medium, release.as_bool()) }
    }

    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        // SAFETY: plain forward.
        unsafe { self.inner.EnumFormatEtc(direction) }
    }

    fn DAdvise(
        &self,
        format: *const FORMATETC,
        advf: u32,
        sink: Ref<'_, IAdviseSink>,
    ) -> Result<u32> {
        // SAFETY: forwards OLE's own arguments.
        unsafe { self.inner.DAdvise(format, advf, sink.as_ref()) }
    }

    fn DUnadvise(&self, connection: u32) -> Result<()> {
        // SAFETY: plain forward.
        unsafe { self.inner.DUnadvise(connection) }
    }

    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        // SAFETY: plain forward.
        unsafe { self.inner.EnumDAdvise() }
    }
}

// ---- drags of rows with no host path (x9 D1) ----------------------------------------------

/// Size of `DROPFILES`: `pFiles` (4), `pt` (8), `fNC` (4), `fWide` (4).
const DROPFILES_LEN: usize = 20;

/// A CF_HDROP block's bytes for `paths`: a `DROPFILES` header with wide names, then each path
/// in UTF-16 with its NUL, then one more NUL.
pub fn dropfiles(paths: &[std::path::PathBuf]) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    let mut bytes = Vec::with_capacity(DROPFILES_LEN + 2);
    bytes.extend_from_slice(&(DROPFILES_LEN as u32).to_le_bytes());
    bytes.extend_from_slice(&[0; 12]); // pt (0, 0) and fNC false.
    bytes.extend_from_slice(&1u32.to_le_bytes()); // fWide.
    for path in paths {
        for unit in path.as_os_str().encode_wide().chain([0]) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// Puts `paths` on `data` as its CF_HDROP, replacing any list it held.
pub fn set_hdrop(data: &IDataObject, paths: &[std::path::PathBuf]) -> Result<()> {
    use windows::Win32::System::Com::DVASPECT_CONTENT;
    let bytes = dropfiles(paths);
    // SAFETY: a new movable block of `bytes.len()` bytes; it is locked once, filled with
    // exactly that many bytes, and unlocked. On success `SetData` (release = true) owns it;
    // on any failure it is still ours and is freed here.
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let to = GlobalLock(block);
        if to.is_null() {
            let _ = GlobalFree(Some(block));
            return Err(E_OUTOFMEMORY.into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(block);
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: block },
            pUnkForRelease: ManuallyDrop::new(None),
        };
        let set = data.SetData(&format, &medium, true);
        if set.is_err() {
            let _ = GlobalFree(Some(block));
        }
        set
    }
}

/// The drop source of a drag of staged rows: on release it waits for the copy into the stage
/// folder to end, puts the real paths on the data object, and only then lets the drop happen.
/// Escape (also while it waits) cancels.
#[implement(windows::Win32::System::Ole::IDropSource)]
pub(crate) struct StagedSource {
    pub(crate) staging: std::sync::Arc<crate::state::drag_stage::Staging>,
    pub(crate) data: IDataObject,
    /// Why the drop did not happen, or what was left out; read once the drag has ended.
    pub(crate) notice: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

impl StagedSource {
    fn say(&self, text: String) {
        if let Ok(mut notice) = self.notice.lock() {
            *notice = Some(text);
        }
    }

    /// The button is up: wait for the copy, then drop or cancel.
    fn released(&self) -> HRESULT {
        use windows::Win32::Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP};
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
        use windows::Win32::UI::WindowsAndMessaging::{IDC_APPSTARTING, LoadCursorW, SetCursor};
        let started = std::time::Instant::now();
        let mut cursor_set = false;
        loop {
            match self.staging.wait(std::time::Duration::from_millis(30)) {
                Some(Ok(staged)) => {
                    tracing::debug!(waited = ?started.elapsed(), "drag out: drop after staging");
                    if let Err(error) = set_hdrop(&self.data, &staged.paths) {
                        self.say(format!("The files could not be handed over ({error})."));
                        return DRAGDROP_S_CANCEL;
                    }
                    if staged.failed > 0 {
                        self.say(left_out(staged.failed));
                    }
                    return DRAGDROP_S_DROP;
                }
                Some(Err(error)) => {
                    if error != "cancelled" {
                        self.say(format!("The items could not be read: {error}."));
                    }
                    return DRAGDROP_S_CANCEL;
                }
                None => {
                    if !cursor_set {
                        // SAFETY: a system cursor; no window or module handle is involved.
                        if let Ok(cursor) = unsafe { LoadCursorW(None, IDC_APPSTARTING) } {
                            // SAFETY: plain call with a live system cursor.
                            unsafe { SetCursor(Some(cursor)) };
                        }
                        cursor_set = true;
                    }
                    // SAFETY: plain call; the high bit says the key is down now.
                    if unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) } < 0 {
                        self.staging.discard();
                        return DRAGDROP_S_CANCEL;
                    }
                }
            }
        }
    }
}

/// The words for `failed` items the copy could not read.
pub fn left_out(failed: u64) -> String {
    if failed == 1 {
        "One item could not be read and was left out.".to_owned()
    } else {
        format!("{failed} items could not be read and were left out.")
    }
}

impl windows::Win32::System::Ole::IDropSource_Impl for StagedSource_Impl {
    fn QueryContinueDrag(
        &self,
        escape: BOOL,
        keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
    ) -> HRESULT {
        use windows::Win32::Foundation::{DRAGDROP_S_CANCEL, S_OK};
        use windows::Win32::System::SystemServices::MK_LBUTTON;
        if escape.as_bool() {
            self.staging.discard();
            return DRAGDROP_S_CANCEL;
        }
        if keys.0 & MK_LBUTTON.0 != 0 {
            return S_OK;
        }
        self.released()
    }

    fn GiveFeedback(&self, _effect: windows::Win32::System::Ole::DROPEFFECT) -> HRESULT {
        windows::Win32::Foundation::DRAGDROP_S_USEDEFAULTCURSORS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_list_block_has_the_header_wide_names_and_two_nuls_at_the_end() {
        let bytes = dropfiles(&[std::path::PathBuf::from(r"C:\a"), "b".into()]);
        assert_eq!(&bytes[0..4], &20u32.to_le_bytes());
        assert_eq!(&bytes[16..20], &1u32.to_le_bytes());
        let units: Vec<u16> = bytes[DROPFILES_LEN..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        let expected: Vec<u16> = "C:\\a\0b\0\0".encode_utf16().collect();
        assert_eq!(units, expected);
    }
}
