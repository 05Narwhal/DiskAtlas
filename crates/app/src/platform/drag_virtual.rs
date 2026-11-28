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

//! The drag of rows with no host path, as virtual files (Y1 T1, slice 3).
//!
//! The data object offers `FileGroupDescriptorW` and `FileContents` (streams read from the
//! engine as the target pulls them) instead of a stage folder's files. Explorer and every target
//! that understands virtual files take them; nothing is copied to the disk before the drop.
//!
//! GPUI accepts nothing from an OS drag but CF_HDROP, read at its `DragEnter`. So CF_HDROP (the
//! predicted paths of a folder that is never made, `drag_stage::virtual_dir`) is offered only
//! while this drag's loop runs **and** the cursor is over a window of this process; a drop there
//! is claimed by `drag_stage::claim` and copies straight from the source. Every other target sees
//! no CF_HDROP: Explorer would take it, ask for the files and find none.
//!
//! The object also answers `IDataObjectAsyncCapability` (asynchronous: true), so Explorer
//! returns from its `Drop` at once and pulls the streams afterwards, with this thread's message
//! loop serving each call. Its `Read`s run on the UI thread (the object is not agile), in chunks
//! of at most [`READ_CAP`] bytes.

// COM FFI: the data object's raw arguments. Every block carries its SAFETY note.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{DV_E_FORMATETC, DV_E_TYMED, E_INVALIDARG, S_OK};
use windows::Win32::System::Com::{
    DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IBindCtx, IDataObject, IDataObject_Impl,
    IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL, TYMED_ISTREAM,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::UI::Shell::{
    CFSTR_FILECONTENTS, CFSTR_FILEDESCRIPTORW, IDataObjectAsyncCapability,
    IDataObjectAsyncCapability_Impl, SHCreateStdEnumFmtEtc,
};
use windows::core::{BOOL, HRESULT, PCWSTR, Ref, Result, implement};

use crate::platform::drop_data::{dropfiles, moveable_block};
use crate::platform::virtual_files::Virtuals;
use crate::platform::virtual_files::ole::{Plan, stream_medium};

/// Most bytes one `Read` of a drag's stream returns: the UI thread serves it.
pub const READ_CAP: u64 = 256 << 10;

/// Whether the cursor is over a window of this process; replaceable in tests.
pub type OverOwnWindow = Box<dyn Fn() -> bool>;

fn registered(name: PCWSTR) -> Option<u16> {
    // SAFETY: every caller passes a constant, NUL-terminated name.
    let format = unsafe { RegisterClipboardFormatW(name) };
    u16::try_from(format).ok().filter(|format| *format != 0)
}

fn etc(format: u16, tymed: i32) -> FORMATETC {
    FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: tymed as u32,
    }
}

/// `inner` (the shell's store, which holds the drag image and what a target stores) wrapped in
/// the virtual files of `plan`. `running` is true while the drag's loop runs; `over_own` says
/// whether the cursor is over a window of this process. `None` when the formats cannot be
/// registered.
pub fn virtual_drag(
    inner: IDataObject,
    files: Virtuals,
    plan: Arc<Plan>,
    predicted: Vec<PathBuf>,
    running: Arc<AtomicBool>,
    over_own: OverOwnWindow,
) -> Option<IDataObject> {
    let descriptor = registered(CFSTR_FILEDESCRIPTORW)?;
    let contents = registered(CFSTR_FILECONTENTS)?;
    Some(
        VirtualDrag {
            inner,
            files,
            plan,
            descriptor,
            contents,
            predicted,
            running,
            over_own,
            operating: Cell::new(false),
        }
        .into(),
    )
}

/// Not agile: COM brings every call to the UI thread, which the stream's cells rely on.
#[implement(IDataObject, IDataObjectAsyncCapability, Agile = false)]
struct VirtualDrag {
    inner: IDataObject,
    /// Held for the streams (and so the flattening's source) while a target still pulls.
    files: Virtuals,
    plan: Arc<Plan>,
    descriptor: u16,
    contents: u16,
    predicted: Vec<PathBuf>,
    running: Arc<AtomicBool>,
    over_own: OverOwnWindow,
    operating: Cell<bool>,
}

impl VirtualDrag_Impl {
    /// Whether CF_HDROP is on offer now: the loop runs and the cursor is over our own window.
    fn offers_hdrop(&self) -> bool {
        self.running.load(Ordering::Acquire) && (self.over_own)()
    }

    fn query(&self, format: *const FORMATETC) -> HRESULT {
        // SAFETY: OLE passes a valid FORMATETC or null; `as_ref` handles null.
        let Some(asked) = (unsafe { format.as_ref() }) else {
            return E_INVALIDARG;
        };
        let yes_or_wrong_tymed = |tymed: i32| {
            if asked.tymed & tymed as u32 == 0 {
                DV_E_TYMED
            } else {
                S_OK
            }
        };
        if asked.cfFormat == self.descriptor {
            yes_or_wrong_tymed(TYMED_HGLOBAL.0)
        } else if asked.cfFormat == self.contents {
            yes_or_wrong_tymed(TYMED_ISTREAM.0)
        } else if asked.cfFormat == CF_HDROP.0 {
            // The shell's store says yes to anything it could make from items: answered here.
            let running = self.running.load(Ordering::Acquire);
            let over_own = (self.over_own)();
            let offered = running && over_own;
            tracing::info!(
                running,
                over_own,
                offered,
                "drag out (virtual): QueryGetData(file list)"
            );
            if offered {
                yes_or_wrong_tymed(TYMED_HGLOBAL.0)
            } else {
                DV_E_FORMATETC
            }
        } else {
            // SAFETY: forwards OLE's own argument.
            unsafe { self.inner.QueryGetData(format) }
        }
    }
}

impl IDataObject_Impl for VirtualDrag_Impl {
    fn GetData(&self, format: *const FORMATETC) -> Result<STGMEDIUM> {
        // SAFETY: OLE passes a valid FORMATETC or null; `as_ref` handles null.
        let Some(asked) = (unsafe { format.as_ref() }) else {
            return Err(E_INVALIDARG.into());
        };
        if asked.cfFormat == self.descriptor {
            if asked.tymed & TYMED_HGLOBAL.0 as u32 == 0 {
                return Err(DV_E_TYMED.into());
            }
            return Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 {
                    hGlobal: moveable_block(&self.plan.descriptor)?,
                },
                pUnkForRelease: ManuallyDrop::new(None),
            });
        }
        if asked.cfFormat == self.contents {
            if asked.tymed & TYMED_ISTREAM.0 as u32 == 0 {
                return Err(DV_E_TYMED.into());
            }
            let index = usize::try_from(asked.lindex)
                .map_err(|_| windows::core::Error::from(DV_E_FORMATETC))?;
            let stream = self
                .files
                .stream(Arc::clone(&self.plan), index)
                .ok_or_else(|| windows::core::Error::from(DV_E_FORMATETC))?;
            return Ok(stream_medium(stream));
        }
        if asked.cfFormat == CF_HDROP.0 {
            let offered = self.offers_hdrop();
            tracing::debug!(offered, "drag out (virtual): the file list was asked for");
            if !offered {
                return Err(DV_E_FORMATETC.into());
            }
            if asked.tymed & TYMED_HGLOBAL.0 as u32 == 0 {
                return Err(DV_E_TYMED.into());
            }
            // A movable block: GPUI reads the handle as a pointer (`drop_data`'s module notes).
            return Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 {
                    hGlobal: moveable_block(&dropfiles(&self.predicted))?,
                },
                pUnkForRelease: ManuallyDrop::new(None),
            });
        }
        // SAFETY: forwards OLE's own argument to the wrapped object.
        unsafe { self.inner.GetData(format) }
    }

    fn GetDataHere(&self, format: *const FORMATETC, medium: *mut STGMEDIUM) -> Result<()> {
        // SAFETY: OLE passes a valid FORMATETC or null; `as_ref` handles null.
        let ours = unsafe { format.as_ref() }.is_some_and(|asked| {
            [self.descriptor, self.contents, CF_HDROP.0].contains(&asked.cfFormat)
        });
        if ours {
            return Err(DV_E_FORMATETC.into());
        }
        // SAFETY: forwards OLE's own arguments.
        unsafe { self.inner.GetDataHere(format, medium) }
    }

    fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
        self.query(format)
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
        // `release` exactly as the caller gave it (the drag image, the target's effect).
        unsafe { self.inner.SetData(format, medium, release.as_bool()) }
    }

    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            // SAFETY: plain forward.
            return unsafe { self.inner.EnumFormatEtc(direction) };
        }
        let mut formats = inner_formats(&self.inner);
        // The file list is ours to gate, never the store's.
        formats.retain(|format| format.cfFormat != CF_HDROP.0);
        formats.insert(0, etc(self.descriptor, TYMED_HGLOBAL.0));
        formats.insert(1, etc(self.contents, TYMED_ISTREAM.0));
        let listed_hdrop = self.offers_hdrop();
        tracing::info!(listed_hdrop, "drag out (virtual): EnumFormatEtc");
        if listed_hdrop {
            formats.push(etc(CF_HDROP.0, TYMED_HGLOBAL.0));
        }
        // SAFETY: the slice lives for the call; the shell copies it.
        unsafe { SHCreateStdEnumFmtEtc(&formats) }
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

/// The formats `inner` lists, in its order.
fn inner_formats(inner: &IDataObject) -> Vec<FORMATETC> {
    // SAFETY: a live data object; the enumerator and the buffers live for the calls.
    let Ok(list) = (unsafe { inner.EnumFormatEtc(DATADIR_GET.0 as u32) }) else {
        return Vec::new();
    };
    let mut formats = Vec::new();
    while formats.len() < 64 {
        let mut next = [FORMATETC::default()];
        let mut fetched = 0;
        // SAFETY: room for one element, and `fetched` is live.
        let _ = unsafe { list.Next(&mut next, Some(&mut fetched)) };
        if fetched != 1 {
            break;
        }
        formats.push(next[0]);
    }
    formats
}

impl IDataObjectAsyncCapability_Impl for VirtualDrag_Impl {
    fn SetAsyncMode(&self, asynchronous: BOOL) -> Result<()> {
        tracing::debug!(
            asynchronous = asynchronous.as_bool(),
            "drag out (virtual): SetAsyncMode"
        );
        Ok(())
    }

    fn GetAsyncMode(&self) -> Result<BOOL> {
        tracing::debug!("drag out (virtual): GetAsyncMode");
        Ok(true.into())
    }

    fn StartOperation(&self, _bind: Ref<'_, IBindCtx>) -> Result<()> {
        self.operating.set(true);
        tracing::info!("drag out (virtual): the target started its asynchronous copy");
        Ok(())
    }

    fn InOperation(&self) -> Result<BOOL> {
        tracing::debug!(
            operating = self.operating.get(),
            "drag out (virtual): InOperation"
        );
        Ok(self.operating.get().into())
    }

    fn EndOperation(&self, result: HRESULT, _bind: Ref<'_, IBindCtx>, effects: u32) -> Result<()> {
        self.operating.set(false);
        tracing::info!(
            result = result.0,
            effects,
            "drag out (virtual): the target ended its copy"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::virtual_files::VirtualSource;
    use disk_atlas_lib::extract::Item;
    use disk_atlas_lib::fs::FileSystem;
    use disk_atlas_lib::fs::native::NativeFs;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;
    use windows::Win32::System::Com::IStream;
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize, ReleaseStgMedium};
    use windows::Win32::UI::Shell::SHCreateDataObject;

    struct Ole;

    impl Ole {
        fn new() -> Ole {
            // SAFETY: test-only; balanced by `Drop` on the same thread.
            unsafe { OleInitialize(None) }.expect("OLE");
            Ole
        }
    }

    impl Drop for Ole {
        fn drop(&mut self) {
            // SAFETY: balances `new`.
            unsafe { OleUninitialize() };
        }
    }

    fn formats(data: &IDataObject) -> Vec<u16> {
        inner_formats(data).iter().map(|f| f.cfFormat).collect()
    }

    /// A drag object over a small native tree, with the gate's two inputs in the caller's hands.
    fn object(
        root: &std::path::Path,
        running: &Arc<AtomicBool>,
        over_own: &Rc<RefCell<bool>>,
    ) -> IDataObject {
        std::fs::create_dir_all(root.join("d")).expect("temp folder");
        std::fs::write(root.join("d").join("a.bin"), vec![7u8; 600_000]).expect("file");
        std::fs::write(root.join("b.txt"), b"hello").expect("file");
        let fs = Arc::new(NativeFs::new(root, "t").expect("fs"));
        let node = |name: &str| fs.lookup(fs.root(), name).expect("lookup").expect("there");
        let items = vec![
            Item {
                node: node("d"),
                name: "d".into(),
            },
            Item {
                node: node("b.txt"),
                name: "b.txt".into(),
            },
        ];
        let files = Virtuals::with_read_cap(
            VirtualSource {
                fs,
                items,
                options: Default::default(),
            },
            READ_CAP,
        );
        let plan = files.verdict(Duration::from_secs(10)).expect("fits");
        // SAFETY: test-only; an empty shell data object.
        let inner = unsafe { SHCreateDataObject(None, None, None::<&IDataObject>) }.expect("store");
        let gate = Rc::clone(over_own);
        virtual_drag(
            inner,
            files,
            plan,
            vec![
                root.join("stage").join("d"),
                root.join("stage").join("b.txt"),
            ],
            Arc::clone(running),
            Box::new(move || *gate.borrow()),
        )
        .expect("data object")
    }

    #[test]
    fn the_file_list_is_offered_only_while_the_loop_runs_over_our_own_window() {
        let _ole = Ole::new();
        let root = std::env::temp_dir().join(format!("da-vdrag-gate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let running = Arc::new(AtomicBool::new(true));
        let over_own = Rc::new(RefCell::new(false));
        let data = object(&root, &running, &over_own);
        let descriptor = registered(CFSTR_FILEDESCRIPTORW).expect("descriptor");
        let contents = registered(CFSTR_FILECONTENTS).expect("contents");
        let hdrop = etc(CF_HDROP.0, TYMED_HGLOBAL.0);
        let asks = |data: &IDataObject| {
            // SAFETY: test-only; a live data object and a FORMATETC that outlives the calls.
            let (query, get) = unsafe { (data.QueryGetData(&hdrop), data.GetData(&hdrop)) };
            let paths = get.map(|mut medium| {
                // SAFETY: the medium holds a movable block: read under its lock, of the size
                // `GlobalSize` reports, then released once.
                unsafe {
                    let block = medium.u.hGlobal;
                    let at = GlobalLock(block).cast::<u8>();
                    let bytes = std::slice::from_raw_parts(at, GlobalSize(block)).to_vec();
                    let _ = GlobalUnlock(block);
                    ReleaseStgMedium(&mut medium);
                    bytes
                }
            });
            (query.is_ok(), paths)
        };

        // Over Explorer: no file list anywhere, the virtual files first.
        let (query, get) = asks(&data);
        assert!(!query && get.is_err());
        let listed = formats(&data);
        assert_eq!(&listed[..2], &[descriptor, contents]);
        assert!(!listed.contains(&CF_HDROP.0));

        // Over one of our windows: the predicted paths, as a movable block.
        *over_own.borrow_mut() = true;
        let (query, get) = asks(&data);
        assert!(query);
        assert!(get.expect("file list").len() > 20);
        assert!(formats(&data).contains(&CF_HDROP.0));

        // The loop has ended (an asynchronous target still pulling): refused even over us.
        running.store(false, Ordering::Release);
        let (query, get) = asks(&data);
        assert!(!query && get.is_err());
        assert!(!formats(&data).contains(&CF_HDROP.0));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_streams_serve_exact_bytes_in_capped_reads_and_the_object_says_asynchronous() {
        let _ole = Ole::new();
        let root = std::env::temp_dir().join(format!("da-vdrag-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let running = Arc::new(AtomicBool::new(true));
        let over_own = Rc::new(RefCell::new(false));
        let data = object(&root, &running, &over_own);
        let contents = registered(CFSTR_FILECONTENTS).expect("contents");
        let mut asked = etc(contents, TYMED_ISTREAM.0);
        asked.lindex = 1;
        // SAFETY: test-only; the medium holds a stream, released once below.
        unsafe {
            let mut medium = data.GetData(&asked).expect("stream");
            let stream: IStream = (*medium.u.pstm).clone().expect("stream");
            let mut chunk = vec![0u8; 1 << 20];
            let mut got = 0u32;
            stream
                .Read(
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    Some(&mut got),
                )
                .ok()
                .expect("read");
            assert_eq!(u64::from(got), READ_CAP, "a short read at the cap");
            assert!(chunk[..got as usize].iter().all(|byte| *byte == 7));
            ReleaseStgMedium(&mut medium);
        }
        let capability: IDataObjectAsyncCapability =
            windows::core::Interface::cast(&data).expect("asynchronous capability");
        // SAFETY: test-only; plain calls on a live object.
        unsafe {
            assert!(capability.GetAsyncMode().expect("mode").as_bool());
            capability.StartOperation(None).expect("start");
            assert!(capability.InOperation().expect("in").as_bool());
            capability.EndOperation(S_OK, None, 1).expect("end");
            assert!(!capability.InOperation().expect("in").as_bool());
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
