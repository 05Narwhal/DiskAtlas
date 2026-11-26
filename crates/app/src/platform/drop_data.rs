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
