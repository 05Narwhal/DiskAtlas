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

use windows::Win32::Foundation::{E_FAIL, E_OUTOFMEMORY, E_UNEXPECTED, GlobalFree, HGLOBAL};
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
    MovableHdrop { inner, late: None }.into()
}

/// Like [`movable_hdrop`], for a drag of staged rows: once the drop has been handed over
/// (`late.released()`), the CF_HDROP is the real file list, and a request for it waits for the
/// copy into the stage folder to end (x9 A1). The wait is the target's own call, not the drop
/// source's, so the drop is never held at the release.
pub(crate) fn staged_hdrop(inner: IDataObject, late: std::sync::Arc<Handover>) -> IDataObject {
    MovableHdrop {
        inner,
        late: Some(late),
    }
    .into()
}

#[implement(IDataObject)]
struct MovableHdrop {
    inner: IDataObject,
    late: Option<std::sync::Arc<Handover>>,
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
        if let Some(late) = self.late.as_ref().filter(|late| late.released())
            && asks_for_hdrop(format)
        {
            let paths = late
                .paths()
                .map_err(|()| windows::core::Error::from(E_FAIL))?;
            return Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 {
                    hGlobal: moveable_block(&dropfiles(&paths))?,
                },
                pUnkForRelease: ManuallyDrop::new(None),
            });
        }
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

/// A new `GMEM_MOVEABLE` block holding `bytes`; the caller owns it.
pub(crate) fn moveable_block(bytes: &[u8]) -> Result<HGLOBAL> {
    // SAFETY: a new movable block of `bytes.len()` bytes, locked once, filled with exactly that
    // many bytes and unlocked; on a failed lock it is freed here.
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let to = GlobalLock(block);
        if to.is_null() {
            let _ = GlobalFree(Some(block));
            return Err(E_OUTOFMEMORY.into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(block);
        Ok(block)
    }
}

/// Puts `paths` on `data` as its CF_HDROP, replacing any list it held.
pub fn set_hdrop(data: &IDataObject, paths: &[std::path::PathBuf]) -> Result<()> {
    use windows::Win32::System::Com::DVASPECT_CONTENT;
    let block = moveable_block(&dropfiles(paths))?;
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
    // SAFETY: `format` and `medium` live for the call; on success `SetData` (release = true)
    // owns the block, on failure it is still ours and is freed here.
    unsafe {
        let set = data.SetData(&format, &medium, true);
        if set.is_err() {
            let _ = GlobalFree(Some(block));
        }
        set
    }
}

/// What the drop source and the data object of a staged drag share (x9 A1).
pub(crate) struct Handover {
    staging: std::sync::Arc<crate::state::drag_stage::Staging>,
    /// Set by the drop source when the button goes up: from then on the file list is the real one.
    released: std::sync::atomic::AtomicBool,
    /// Why the drop did not happen, or what was left out; read once the drag has ended.
    notice: std::sync::Mutex<Option<String>>,
}

impl Handover {
    pub(crate) fn new(staging: std::sync::Arc<crate::state::drag_stage::Staging>) -> Self {
        Handover {
            staging,
            released: std::sync::atomic::AtomicBool::new(false),
            notice: std::sync::Mutex::new(None),
        }
    }

    fn released(&self) -> bool {
        self.released.load(std::sync::atomic::Ordering::Acquire)
    }

    fn say(&self, text: String) {
        if let Ok(mut notice) = self.notice.lock() {
            *notice = Some(text);
        }
    }

    /// The words for the user, once, after the drag has ended.
    pub(crate) fn take_notice(&self) -> Option<String> {
        self.notice.lock().ok().and_then(|mut held| held.take())
    }

    /// The real paths, waiting for the copy to end. The wait keeps this thread's messages
    /// flowing ([`pump`]), so the window stays alive while a target waits for its files.
    fn paths(&self) -> std::result::Result<Vec<std::path::PathBuf>, ()> {
        let started = std::time::Instant::now();
        let mut said = false;
        let result = loop {
            if let Some(result) = self.staging.wait(std::time::Duration::from_millis(15)) {
                break result;
            }
            // Watchdog (Y1 item 8): the target's thread is blocked on this call until the copy
            // ends. If the target is Explorer, its taskbar and desktop wait too.
            if !said && started.elapsed() > std::time::Duration::from_secs(1) {
                said = true;
                tracing::warn!("watchdog: a drop target waits on the staged copy for over 1 s");
            }
            if !pump() {
                self.staging.discard();
                return Err(());
            }
        };
        tracing::debug!(waited = ?started.elapsed(), "drag out: file list asked for after the drop");
        match result {
            Ok(staged) => {
                if staged.failed > 0 {
                    self.say(left_out(staged.failed));
                }
                Ok(staged.paths)
            }
            Err(error) => {
                if error != "cancelled" {
                    self.say(format!("The items could not be read: {error}."));
                }
                Err(())
            }
        }
    }
}

/// Dispatches the messages waiting for this thread. `false` when the app is quitting.
pub(crate) fn pump() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, TranslateMessage, WM_QUIT,
    };
    let mut message = MSG::default();
    // At most this many per round, so a flood of input cannot starve the wait's own check.
    for _ in 0..256 {
        // SAFETY: `message` is a live MSG; a null window takes every window of this thread.
        if !unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            return true;
        }
        if message.message == WM_QUIT {
            // SAFETY: plain call; hands the quit on to the loop that owns this thread.
            unsafe { PostQuitMessage(message.wParam.0 as i32) };
            return false;
        }
        // SAFETY: `message` came from `PeekMessageW` just now.
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    true
}

/// The drop source of a drag of staged rows. On release it hands the drop over at once: the
/// target's request for the files waits for the copy (see [`Handover::paths`]), never this
/// thread's drag loop. Escape cancels.
#[implement(windows::Win32::System::Ole::IDropSource)]
pub(crate) struct StagedSource {
    pub(crate) handover: std::sync::Arc<Handover>,
}

impl StagedSource {
    /// The button is up: drop, unless the copy has already failed.
    fn released(&self) -> HRESULT {
        use windows::Win32::Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP};
        if let Some(Err(error)) = self.handover.staging.wait(std::time::Duration::ZERO) {
            if error != "cancelled" {
                self.handover
                    .say(format!("The items could not be read: {error}."));
            }
            return DRAGDROP_S_CANCEL;
        }
        // GPUI reads CF_HDROP on drag enter and never asks again, so a drop onto one of our own
        // windows needs the real files at the release: hold it for that target only (x9 A1c).
        let copy_running = self
            .handover
            .staging
            .wait(std::time::Duration::ZERO)
            .is_none();
        let ours = cursor_over_own_window();
        if ours && crate::state::drag_stage::is_live() {
            // A drop inside the app copies from the source itself (`drag_stage::claim`, which
            // also stops the stage): do not wait for the stage here.
            self.handover
                .released
                .store(true, std::sync::atomic::Ordering::Release);
            return DRAGDROP_S_DROP;
        }
        if must_wait_at_release(ours, copy_running) {
            let result = loop {
                if let Some(result) = self
                    .handover
                    .staging
                    .wait(std::time::Duration::from_millis(15))
                {
                    break result;
                }
            };
            if let Err(error) = result {
                if error != "cancelled" {
                    self.handover
                        .say(format!("The items could not be read: {error}."));
                }
                return DRAGDROP_S_CANCEL;
            }
        }
        self.handover
            .released
            .store(true, std::sync::atomic::Ordering::Release);
        DRAGDROP_S_DROP
    }
}

/// Whether the release must wait for the stage: only for a drop onto a window of this process
/// (it reads the list at drag enter, so the predicted files must exist) while the copy runs.
/// Explorer and every other target ask for the files after the drop and wait in their own call.
pub(crate) fn must_wait_at_release(target_is_ours: bool, copy_running: bool) -> bool {
    target_is_ours && copy_running
}

/// Whether the window under the cursor belongs to this process.
pub(crate) fn cursor_over_own_window() -> bool {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetCursorPos, GetWindowThreadProcessId, WindowFromPoint,
    };
    let mut point = POINT::default();
    // SAFETY: `point` is a live POINT for the call.
    if unsafe { GetCursorPos(&mut point) }.is_err() {
        return false;
    }
    // SAFETY: plain calls with a point and the window handle they return; a null or foreign
    // handle only yields a zero or foreign process id.
    unsafe {
        let window = WindowFromPoint(point);
        if window.0.is_null() {
            return false;
        }
        let root = GetAncestor(window, GA_ROOT);
        let mut process = 0u32;
        GetWindowThreadProcessId(
            if root.0.is_null() { window } else { root },
            Some(&mut process),
        );
        process != 0 && process == GetCurrentProcessId()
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
            self.handover.staging.discard();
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
    fn only_a_running_copy_and_our_own_window_hold_the_release() {
        assert!(must_wait_at_release(true, true));
        assert!(!must_wait_at_release(true, false));
        assert!(!must_wait_at_release(false, true));
        assert!(!must_wait_at_release(false, false));
    }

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
