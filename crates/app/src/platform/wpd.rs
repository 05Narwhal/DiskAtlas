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

//! Phones and cameras on Windows (x2 §3.6), read-only, through Windows Portable Devices.
//!
//! `list_devices` enumerates the devices and their storages. `open_storage` opens one storage as a
//! [`WpdFs`], a [`FileSystem`] the app mounts like an archive.
//!
//! # COM threading
//!
//! The `windows` crate's interfaces are not `Send`. Every opened device lives on ONE dedicated
//! worker thread: it runs `CoInitializeEx(MTA)`, opens the device, and keeps the content,
//! properties and resources interfaces plus the open folder enumerators. [`WpdFs`] sends requests
//! over a channel and waits for the reply, at most [`REQUEST_TIMEOUT`] without a sign of life (a
//! transfer reports progress per chunk). A request that times out marks the device dead: every
//! later call fails at once. When the last handle (the filesystem and its open listings) is
//! dropped, the channel closes and the worker ends: `IPortableDevice::Close`, release the
//! interfaces, then `CoUninitialize`, in that order. The worker is never joined, so a device that
//! hangs inside a COM call cannot block the thread that dropped the handle.
//!
//! # Hostile input
//!
//! Everything a device says is hostile: object names go through `names::sanitize` and are made
//! unique per folder, strings are read with a length bound, sizes and dates are range-checked,
//! folders stop at [`MAX_CHILDREN`], the object table stops at [`MAX_NODES`], and a transfer is
//! cut off at the declared size plus a margin.
#![allow(unsafe_code)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use disk_atlas_lib::archive::ExtractionCache;
use disk_atlas_lib::error::{CorruptKind, Corruption, Error, IoContext, Location, Result};
use disk_atlas_lib::extract::HostRules;
use disk_atlas_lib::extract::names::{NameSet, sanitize};
use disk_atlas_lib::fs::native::NativeFs;
use disk_atlas_lib::fs::{
    DirBatch, DirEntry, DirProgress, DirStream, EntryFlags, FileSystem, Metadata, NodeId, NodeKind,
    Stream, Timestamp, VolumeInfo,
};
use disk_atlas_lib::io::block::BlockSource;
use disk_atlas_lib::io::file::FileSource;
use windows::Win32::Devices::PortableDevices::{
    IPortableDevice, IPortableDeviceContent, IPortableDeviceDataStream,
    IPortableDeviceKeyCollection, IPortableDeviceManager, IPortableDevicePropVariantCollection,
    IPortableDeviceProperties, IPortableDeviceResources, IPortableDeviceValues,
    PORTABLE_DEVICE_DELETE_NO_RECURSION, PORTABLE_DEVICE_DELETE_WITH_RECURSION, PortableDeviceFTM,
    PortableDeviceKeyCollection, PortableDeviceManager, PortableDevicePropVariantCollection,
    PortableDeviceValues, WPD_CLIENT_DESIRED_ACCESS, WPD_CLIENT_MAJOR_VERSION,
    WPD_CLIENT_MINOR_VERSION, WPD_CLIENT_NAME, WPD_CLIENT_REVISION,
    WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE, WPD_CONTENT_TYPE_FOLDER,
    WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT, WPD_CONTENT_TYPE_GENERIC_FILE, WPD_DEVICE_OBJECT_ID,
    WPD_DEVICE_TYPE, WPD_DEVICE_TYPE_CAMERA, WPD_DEVICE_TYPE_PHONE,
    WPD_FUNCTIONAL_CATEGORY_STORAGE, WPD_FUNCTIONAL_OBJECT_CATEGORY, WPD_OBJECT_CONTENT_TYPE,
    WPD_OBJECT_DATE_MODIFIED, WPD_OBJECT_FORMAT, WPD_OBJECT_FORMAT_UNSPECIFIED, WPD_OBJECT_NAME,
    WPD_OBJECT_ORIGINAL_FILE_NAME, WPD_OBJECT_PARENT_ID, WPD_OBJECT_SIZE, WPD_RESOURCE_DEFAULT,
    WPD_STORAGE_ACCESS_CAPABILITY, WPD_STORAGE_ACCESS_CAPABILITY_READ_ONLY_WITH_OBJECT_DELETION,
    WPD_STORAGE_ACCESS_CAPABILITY_READ_ONLY_WITHOUT_OBJECT_DELETION,
    WPD_STORAGE_ACCESS_CAPABILITY_READWRITE, WPD_STORAGE_CAPACITY, WPD_STORAGE_DESCRIPTION,
    WPD_STORAGE_FREE_SPACE_IN_BYTES,
};
use windows::Win32::Foundation::{E_INVALIDARG, PROPERTYKEY};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemAlloc,
    CoTaskMemFree, CoUninitialize, IStream, STGC_DEFAULT, STGM_READ,
};
use windows::Win32::System::Variant::{VT_DATE, VT_ERROR, VT_LPWSTR};
use windows::core::{GUID, HRESULT, HSTRING, Interface, PWSTR};

/// Longest wait for a device to answer (or, in a transfer, to deliver the next chunk).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Longest wait for the device list: opening each device can take a while.
const LIST_TIMEOUT: Duration = Duration::from_secs(90);

/// Children listed per folder. Past this the listing ends with an error (the entries already
/// delivered stay valid), which the app shows as a folder too large to list.
pub const MAX_CHILDREN: usize = 100_000;

/// Object ids remembered per opened storage (each costs its record plus the id string).
pub const MAX_NODES: usize = 500_000;

/// Folders whose finished listing is kept for `lookup`.
const MAX_CACHED_FOLDERS: usize = 64;

/// Open folder enumerators the worker keeps at once.
const MAX_OPEN_LISTINGS: usize = 32;

/// Objects asked of the device per call to `Next`.
const CHUNK: usize = 64;

/// Longest string read from a device, in UTF-16 units.
const MAX_STRING_UNITS: usize = 4096;

/// Devices read from the manager, and storages read from a device.
const MAX_DEVICES: usize = 64;
const MAX_STORAGES: usize = 64;

/// A transfer may run past the declared size by this much before it is cut off.
const SIZE_MARGIN: u64 = 1 << 20;

/// `WPD_CLIENT_DESIRED_ACCESS` values (GENERIC_READ, GENERIC_READ | GENERIC_WRITE). The write one
/// is only used by a connection opened for a write the user asked for.
const ACCESS_READ: u32 = 0x8000_0000;
const ACCESS_READ_WRITE: u32 = 0xC000_0000;

/// Longest name sent to a device, in UTF-16 units.
const MAX_DEVICE_NAME_UNITS: usize = 255;

/// Deepest folder tree walked on the host (upload) or the device (delete without recursion).
const MAX_TREE_DEPTH: usize = 256;

/// Tries for a free "name (n)".
const MAX_NAME_TRIES: u32 = 1000;

/// File name prefix of the spooled copies in the cache folder.
pub(crate) const SPOOL_PREFIX: &str = "atlas-wpd-";

/// What the device says it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WpdKind {
    /// A phone or tablet.
    Phone,
    /// A camera.
    Camera,
    /// Anything else (media players, generic MTP).
    Other,
}

/// A portable device.
#[derive(Debug, Clone)]
pub struct WpdDevice {
    /// The PnP device id, to pass to [`open_storage`].
    pub id: String,
    /// The friendly name.
    pub name: String,
    /// The manufacturer, empty when the device does not say.
    #[allow(dead_code)] // Kept for a later Properties line.
    pub manufacturer: String,
    /// Phone, camera or other.
    pub kind: WpdKind,
    /// The storages (internal storage, SD card). Empty while a phone is locked.
    pub storages: Vec<WpdStorage>,
}

/// One storage of a device.
#[derive(Debug, Clone)]
pub struct WpdStorage {
    /// The storage's object id, to pass to [`open_storage`].
    pub object_id: String,
    /// The storage's name.
    pub name: String,
    /// Size in bytes, if the device says.
    pub capacity: Option<u64>,
    /// Free bytes, if the device says.
    pub free: Option<u64>,
    /// What the device allows: writing, deleting.
    pub access: StorageAccess,
}

/// `WPD_STORAGE_ACCESS_CAPABILITY` of a storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageAccess {
    /// Files can be added, changed and deleted.
    ReadWrite,
    /// Read only, nothing can be deleted.
    ReadOnly,
    /// Read only, but existing objects can be deleted.
    ReadOnlyWithDeletion,
    /// The device did not say.
    Unknown,
}

impl StorageAccess {
    /// Maps the raw capability value; `None` (the property is absent) and any value outside the
    /// three defined ones are `Unknown`.
    fn from_raw(raw: Option<u32>) -> Self {
        match raw.and_then(|v| i32::try_from(v).ok()) {
            Some(v) if v == WPD_STORAGE_ACCESS_CAPABILITY_READWRITE.0 => Self::ReadWrite,
            Some(v) if v == WPD_STORAGE_ACCESS_CAPABILITY_READ_ONLY_WITHOUT_OBJECT_DELETION.0 => {
                Self::ReadOnly
            }
            Some(v) if v == WPD_STORAGE_ACCESS_CAPABILITY_READ_ONLY_WITH_OBJECT_DELETION.0 => {
                Self::ReadOnlyWithDeletion
            }
            _ => Self::Unknown,
        }
    }

    /// Unknown counts as writable: many phones leave the property out and still take files.
    pub fn writable(self) -> bool {
        matches!(self, Self::ReadWrite | Self::Unknown)
    }

    /// Unknown counts as deletable, for the same reason.
    pub fn can_delete(self) -> bool {
        matches!(
            self,
            Self::ReadWrite | Self::ReadOnlyWithDeletion | Self::Unknown
        )
    }
}

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fail {
    NotConnected,
    Denied,
    NotFound,
    TimedOut,
    TooLarge,
    Cancelled,
    Other,
}

/// An error from the worker, in a form that crosses threads.
#[derive(Debug, Clone)]
struct WpdError {
    fail: Fail,
    detail: String,
}

impl WpdError {
    fn new(fail: Fail, detail: impl Into<String>) -> Self {
        Self {
            fail,
            detail: detail.into(),
        }
    }

    fn from_com(e: &windows::core::Error, what: &str) -> Self {
        // HRESULT_FROM_WIN32 codes: DEVICE_NOT_CONNECTED, NOT_READY, DEVICE_NOT_AVAILABLE,
        // ACCESS_DENIED, NOT_FOUND, FILE_NOT_FOUND, PATH_NOT_FOUND.
        let fail = match e.code().0 as u32 {
            0x8007_048F | 0x8007_0015 | 0x8007_10DF => Fail::NotConnected,
            0x8007_0005 => Fail::Denied,
            0x8007_0490 | 0x8007_0002 | 0x8007_0003 => Fail::NotFound,
            _ => Fail::Other,
        };
        Self::new(fail, format!("{what}: {e}"))
    }

    fn into_error(self, device: &str) -> Error {
        self.into_error_op(device, "reading")
    }

    fn into_error_op(self, device: &str, op: &'static str) -> Error {
        let context = IoContext::Path {
            op,
            path: PathBuf::from(device),
        };
        match self.fail {
            Fail::Cancelled => Error::Cancelled,
            Fail::Denied => Error::AccessDenied { context },
            Fail::TooLarge => Corruption::new(
                "portable device",
                Location::Unspecified,
                CorruptKind::LimitExceeded {
                    what: "bytes in a transfer",
                    limit: 0,
                },
            )
            .into(),
            fail => {
                let kind = match fail {
                    Fail::NotConnected => io::ErrorKind::NotConnected,
                    Fail::NotFound => io::ErrorKind::NotFound,
                    Fail::TimedOut => io::ErrorKind::TimedOut,
                    _ => io::ErrorKind::Other,
                };
                Error::io(context, io::Error::new(kind, self.detail))
            }
        }
    }
}

type WResult<T> = std::result::Result<T, WpdError>;

fn com<T>(r: windows::core::Result<T>, what: &str) -> WResult<T> {
    r.map_err(|e| WpdError::from_com(&e, what))
}

fn limit_error(what: &'static str, limit: u64) -> Error {
    Corruption::new(
        "portable device",
        Location::Unspecified,
        CorruptKind::LimitExceeded { what, limit },
    )
    .into()
}

// ---------------------------------------------------------------------------------------------
// Pure helpers (tested without a device)
// ---------------------------------------------------------------------------------------------

/// The name an object is shown under: sanitized for a Windows host and unique in its folder. An
/// empty or missing name becomes "Unnamed".
fn display_name(raw: Option<&str>, taken: &mut NameSet) -> String {
    let raw = match raw.map(str::trim) {
        Some(name) if !name.is_empty() => name,
        _ => "Unnamed",
    };
    let clean = sanitize(raw, HostRules::Windows);
    taken.unique(&clean, HostRules::Windows)
}

/// An OLE date (days since 1899-12-30) as a timestamp. `None` for NaN, infinity and dates outside
/// the years 1 to 9999.
fn ole_date_to_timestamp(days: f64) -> Option<Timestamp> {
    if !days.is_finite() || !(-657_000.0..=2_958_466.0).contains(&days) {
        return None;
    }
    let seconds = ((days - 25_569.0) * 86_400.0).floor();
    // In range: checked above, a few hundred billion at most.
    Some(Timestamp::from_unix(seconds as i64, 0))
}

fn fold(name: &str) -> String {
    name.chars().flat_map(char::to_lowercase).collect()
}

/// Why `name` cannot be sent to a device as a file or folder name, or `Ok` when it can. Devices
/// are stricter than the host: no path characters, no wildcards, no control characters.
fn check_device_name(name: &str) -> std::result::Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("the name is empty");
    }
    if name == "." || name == ".." {
        return Err("the name is reserved");
    }
    if name.chars().any(|c| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return Err("the name has a character a device does not take");
    }
    if name.encode_utf16().count() > MAX_DEVICE_NAME_UNITS {
        return Err("the name is too long");
    }
    Ok(())
}

/// `name`, or the first free "name (2)", "name (3)" and so on (the number goes before the last
/// dot of a file name, as `ops::unique_name` does). `taken` holds folded names. `None` after
/// [`MAX_NAME_TRIES`] tries. Every candidate passes [`check_device_name`].
fn free_name(taken: &HashSet<String>, name: &str) -> Option<String> {
    if !taken.contains(&fold(name)) {
        return Some(name.to_owned());
    }
    let (base, extension) = name.split_at(crate::ops::stem_len(name));
    (2..=MAX_NAME_TRIES)
        .map(|n| format!("{base} ({n}){extension}"))
        .find(|candidate| !taken.contains(&fold(candidate)) && check_device_name(candidate).is_ok())
}

/// One thing to copy: a file or a folder, and the planned folder it goes in (`None`: the target).
#[derive(Debug)]
struct PlanItem {
    parent: Option<usize>,
    name: String,
    path: PathBuf,
    is_dir: bool,
    size: u64,
}

/// What a copy will do, worked out (and bounded) before anything is written. A folder comes
/// before what is in it.
#[derive(Debug, Default)]
struct Plan {
    items: Vec<PlanItem>,
    bytes: u64,
    files: u64,
    folders: u64,
    skipped_links: u64,
    skipped_names: u64,
}

#[derive(Debug, Clone, Copy)]
struct PlanLimits {
    max_children: usize,
    max_total: usize,
    max_depth: usize,
}

/// True for a symlink or any other reparse point (junctions, OneDrive placeholders).
fn is_link(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    md.file_type().is_symlink() || md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn host_error(op: &'static str, path: &Path, e: io::Error) -> Error {
    Error::io(
        IoContext::Path {
            op,
            path: path.to_path_buf(),
        },
        e,
    )
}

impl Plan {
    fn add(&mut self, item: PlanItem, limits: PlanLimits) -> Result<usize> {
        if self.items.len() >= limits.max_total {
            return Err(limit_error("entries in one copy", limits.max_total as u64));
        }
        if item.is_dir {
            self.folders += 1;
        } else {
            self.files += 1;
            self.bytes = self
                .bytes
                .checked_add(item.size)
                .ok_or_else(|| limit_error("bytes in one copy", u64::MAX))?;
        }
        self.items.push(item);
        Ok(self.items.len() - 1)
    }
}

/// Walks `sources` on the host. Symlinks and reparse points are skipped and counted; so are
/// names a device would not take. The walk is bounded by `limits`, an error when one is passed.
fn plan_sources(sources: &[PathBuf], limits: PlanLimits) -> Result<Plan> {
    let mut plan = Plan::default();
    // (folder on the host, its index in the plan, its depth): each folder is walked once.
    let mut stack: Vec<(PathBuf, usize, usize)> = Vec::new();
    for source in sources {
        let md = std::fs::symlink_metadata(source).map_err(|e| host_error("reading", source, e))?;
        if is_link(&md) || !(md.is_dir() || md.is_file()) {
            plan.skipped_links += 1;
            continue;
        }
        let Some(name) = source.file_name().and_then(|n| n.to_str()) else {
            plan.skipped_names += 1;
            continue;
        };
        if check_device_name(name).is_err() {
            plan.skipped_names += 1;
            continue;
        }
        let index = plan.add(
            PlanItem {
                parent: None,
                name: name.to_owned(),
                path: source.clone(),
                is_dir: md.is_dir(),
                size: if md.is_dir() { 0 } else { md.len() },
            },
            limits,
        )?;
        if md.is_dir() {
            stack.push((source.clone(), index, 0));
        }
    }
    // Bounded: every folder is pushed once, and the plan stops at `max_total` entries.
    while let Some((dir, index, depth)) = stack.pop() {
        if depth > limits.max_depth {
            return Err(limit_error("folder depth", limits.max_depth as u64));
        }
        let mut children: Vec<(String, PathBuf, std::fs::Metadata)> = Vec::new();
        let mut seen = 0usize;
        for entry in std::fs::read_dir(&dir).map_err(|e| host_error("listing", &dir, e))? {
            seen += 1;
            if seen > limits.max_children {
                return Err(limit_error(
                    "entries in one folder",
                    limits.max_children as u64,
                ));
            }
            let entry = entry.map_err(|e| host_error("listing", &dir, e))?;
            let md = entry
                .metadata()
                .map_err(|e| host_error("reading", &entry.path(), e))?;
            match entry.file_name().into_string() {
                Ok(name) => children.push((name, entry.path(), md)),
                Err(_) => plan.skipped_names += 1,
            }
        }
        children.sort_by(|a, b| a.0.cmp(&b.0));
        let mut taken: HashSet<String> = HashSet::new();
        let mut subfolders = Vec::new();
        for (name, path, md) in children {
            if is_link(&md) || !(md.is_dir() || md.is_file()) {
                plan.skipped_links += 1;
                continue;
            }
            if check_device_name(&name).is_err() || !taken.insert(fold(&name)) {
                plan.skipped_names += 1;
                continue;
            }
            let is_dir = md.is_dir();
            let child = plan.add(
                PlanItem {
                    parent: Some(index),
                    name,
                    path: path.clone(),
                    is_dir,
                    size: if is_dir { 0 } else { md.len() },
                },
                limits,
            )?;
            if is_dir {
                subfolders.push((path, child, depth + 1));
            }
        }
        stack.extend(subfolders.into_iter().rev());
    }
    Ok(plan)
}

/// What the listing told about one object.
#[derive(Debug, Clone)]
struct NodeRec {
    object_id: String,
    #[allow(dead_code)]
    name: String,
    kind: NodeKind,
    size: Option<u64>,
    modified: Option<Timestamp>,
}

/// Object ids and what is known about them, named by consecutive [`NodeId`]s from 1. Bounded: it
/// never grows past `cap`, and an id is interned once however often its folder is listed.
struct Interner {
    recs: Vec<NodeRec>,
    by_object: HashMap<String, usize>,
    cap: usize,
}

impl Interner {
    fn new(root: NodeRec, cap: usize) -> Self {
        let mut by_object = HashMap::new();
        by_object.insert(root.object_id.clone(), 0);
        Self {
            recs: vec![root],
            by_object,
            cap: cap.max(1),
        }
    }

    /// The node for `rec.object_id`, updated to `rec`; `None` when the table is full.
    fn intern(&mut self, rec: NodeRec) -> Option<NodeId> {
        if let Some(&index) = self.by_object.get(&rec.object_id) {
            let slot = self.recs.get_mut(index)?;
            *slot = rec;
            return Some(NodeId(index as u64 + 1));
        }
        if self.recs.len() >= self.cap {
            return None;
        }
        let index = self.recs.len();
        self.by_object.insert(rec.object_id.clone(), index);
        self.recs.push(rec);
        Some(NodeId(index as u64 + 1))
    }

    fn get(&self, node: NodeId) -> Option<&NodeRec> {
        let index = usize::try_from(node.0.checked_sub(1)?).ok()?;
        let rec = self.recs.get(index)?;
        // A removed object is no longer in `by_object`: its node answers `NotFound`.
        (self.by_object.get(&rec.object_id) == Some(&index)).then_some(rec)
    }

    /// Forgets `node` (its object was deleted from the device). The slot stays used.
    fn remove(&mut self, node: NodeId) {
        if let Some(rec) = self.get(node) {
            let id = rec.object_id.clone();
            self.by_object.remove(&id);
        }
    }
}

/// Finished listings of the last [`MAX_CACHED_FOLDERS`] folders: folded name to node.
#[derive(Default)]
struct FolderCache {
    order: VecDeque<NodeId>,
    maps: HashMap<NodeId, Arc<HashMap<String, NodeId>>>,
}

impl FolderCache {
    fn get(&self, dir: NodeId) -> Option<Arc<HashMap<String, NodeId>>> {
        self.maps.get(&dir).cloned()
    }

    fn put(&mut self, dir: NodeId, entries: &[(String, NodeId)]) {
        let map: HashMap<String, NodeId> = entries
            .iter()
            .map(|(name, node)| (fold(name), *node))
            .collect();
        if self.maps.insert(dir, Arc::new(map)).is_none() {
            self.order.push_back(dir);
        }
        while self.order.len() > MAX_CACHED_FOLDERS {
            if let Some(old) = self.order.pop_front() {
                self.maps.remove(&old);
            }
        }
    }

    /// Drops the listing of `dir`.
    fn remove(&mut self, dir: NodeId) {
        if self.maps.remove(&dir).is_some() {
            self.order.retain(|d| *d != dir);
        }
    }

    /// Drops the listing of every folder that holds one of `nodes`, and of the nodes themselves.
    fn forget_nodes(&mut self, nodes: &[NodeId]) {
        self.maps
            .retain(|dir, map| !nodes.contains(dir) && !map.values().any(|n| nodes.contains(n)));
        let maps = &self.maps;
        self.order.retain(|d| maps.contains_key(d));
    }

    fn clear(&mut self) {
        self.maps.clear();
        self.order.clear();
    }
}

// ---------------------------------------------------------------------------------------------
// COM helpers (worker thread only)
// ---------------------------------------------------------------------------------------------

/// Keeps COM initialized on this thread. Declare it before every interface on the thread, so the
/// interfaces are released first.
struct ComGuard;

impl ComGuard {
    fn new() -> WResult<Self> {
        // SAFETY: plain call with no pointers; paired with `CoUninitialize` in `Drop` only when
        // it succeeded (S_OK or S_FALSE both count and both need the pairing).
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() {
            return Err(WpdError::new(
                Fail::Other,
                format!("COM could not start: {hr:?}"),
            ));
        }
        Ok(Self)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        // SAFETY: balances the successful `CoInitializeEx` in `new`, on the same thread (the
        // guard is never moved to another thread: it is a local of the worker function).
        unsafe { CoUninitialize() };
    }
}

/// Reads and frees a string the device allocated with `CoTaskMemAlloc`. At most `max` units are
/// read, so an unterminated string cannot run past its allocation.
fn take_pwstr(p: PWSTR, max: usize) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let mut len = 0usize;
    // SAFETY: `p` points to a NUL-terminated UTF-16 string from COM. The loop stops at the NUL or
    // after `max` units, and every unit it reads comes before the NUL, so it is inside the
    // allocation. The slice covers only those `len` units.
    let text = unsafe {
        while len < max && *p.0.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p.0, len))
    };
    // SAFETY: the string was allocated by COM for us and is freed exactly once, here; `p` is not
    // used afterwards.
    unsafe { CoTaskMemFree(Some(p.0 as *const core::ffi::c_void)) };
    Some(text)
}

fn hs(s: &str) -> HSTRING {
    HSTRING::from(s)
}

/// The two-call pattern of `GetDeviceFriendlyName` and friends: ask for the length, then read.
fn read_manager_string(
    call: &dyn Fn(PWSTR, *mut u32) -> windows::core::Result<()>,
) -> Option<String> {
    let mut len: u32 = 0;
    call(PWSTR::null(), &mut len).ok()?;
    let len = (len as usize).min(MAX_STRING_UNITS);
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len];
    let mut got = len as u32;
    call(PWSTR(buf.as_mut_ptr()), &mut got).ok()?;
    let end = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// One opened device and the interfaces on it. Lives on its worker thread only.
struct DeviceCtx {
    device: IPortableDevice,
    content: IPortableDeviceContent,
    props: IPortableDeviceProperties,
    resources: IPortableDeviceResources,
    /// Name, type, size and date of an object.
    object_keys: IPortableDeviceKeyCollection,
}

impl Drop for DeviceCtx {
    fn drop(&mut self) {
        // SAFETY: `device` is a live interface on its own thread. Close first; the interfaces
        // are then released as the fields drop, and `ComGuard` (declared earlier in the worker)
        // uninitializes COM last.
        let _ = unsafe { self.device.Close() };
    }
}

fn key_collection(keys: &[PROPERTYKEY]) -> WResult<IPortableDeviceKeyCollection> {
    // SAFETY: creates a COM object on an initialized thread; `Add` gets pointers to live keys
    // that it copies.
    unsafe {
        let collection: IPortableDeviceKeyCollection = com(
            CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER),
            "creating a key collection",
        )?;
        for key in keys {
            com(collection.Add(key), "adding a property key")?;
        }
        Ok(collection)
    }
}

fn open_device(device_id: &str, access: u32) -> WResult<DeviceCtx> {
    // SAFETY: COM calls on an initialized thread. The client info and the id string outlive the
    // `Open` call that reads them.
    unsafe {
        let device: IPortableDevice = com(
            CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER),
            "creating the device",
        )?;
        let info: IPortableDeviceValues = com(
            CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER),
            "creating the client info",
        )?;
        com(
            info.SetStringValue(&WPD_CLIENT_NAME, &hs("Disk Atlas")),
            "client name",
        )?;
        com(
            info.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 1),
            "client version",
        )?;
        com(
            info.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 0),
            "client version",
        )?;
        com(
            info.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0),
            "client version",
        )?;
        // SECURITY_IMPERSONATION, the level the WPD samples use.
        com(
            info.SetUnsignedIntegerValue(&WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE, 2),
            "client security",
        )?;
        // GENERIC_READ for every connection but the lazily opened writer (`ACCESS_READ_WRITE`).
        com(
            info.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, access),
            "client access",
        )?;
        com(device.Open(&hs(device_id), &info), "opening the device")?;
        let content = com(device.Content(), "reading the content interface")?;
        let props = com(content.Properties(), "reading the properties interface")?;
        let resources = com(content.Transfer(), "reading the resources interface")?;
        let object_keys = key_collection(&[
            WPD_OBJECT_ORIGINAL_FILE_NAME,
            WPD_OBJECT_NAME,
            WPD_OBJECT_CONTENT_TYPE,
            WPD_OBJECT_SIZE,
            WPD_OBJECT_DATE_MODIFIED,
        ])?;
        Ok(DeviceCtx {
            device,
            content,
            props,
            resources,
            object_keys,
        })
    }
}

/// What the device reported about one object.
struct RawObj {
    object_id: String,
    name: Option<String>,
    is_folder: bool,
    size: Option<u64>,
    modified: Option<Timestamp>,
}

impl DeviceCtx {
    fn read_object(&self, object_id: &str) -> WResult<RawObj> {
        // SAFETY: COM calls on this thread. The strings the device returns are read and freed by
        // `take_pwstr`; the PROPVARIANT frees itself when dropped.
        unsafe {
            let values = com(
                self.props.GetValues(&hs(object_id), &self.object_keys),
                "reading object properties",
            )?;
            let text = |key: &PROPERTYKEY| {
                values
                    .GetStringValue(key)
                    .ok()
                    .and_then(|p| take_pwstr(p, MAX_STRING_UNITS))
            };
            let name = text(&WPD_OBJECT_ORIGINAL_FILE_NAME)
                .filter(|n| !n.is_empty())
                .or_else(|| text(&WPD_OBJECT_NAME));
            let content_type = values.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE).ok();
            let is_folder = content_type.is_some_and(|g| {
                g == WPD_CONTENT_TYPE_FOLDER || g == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT
            });
            let size = values.GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE).ok();
            let modified = values
                .GetValue(&WPD_OBJECT_DATE_MODIFIED)
                .ok()
                .and_then(|v| {
                    if v.vt() == VT_DATE {
                        ole_date_to_timestamp(v.Anonymous.Anonymous.Anonymous.date)
                    } else {
                        None
                    }
                });
            Ok(RawObj {
                object_id: object_id.to_owned(),
                name,
                is_folder,
                size: if is_folder { None } else { size },
                modified,
            })
        }
    }

    /// Name, capacity and free space of `object_id` when it is a storage.
    fn read_storage(&self, object_id: &str) -> Option<WpdStorage> {
        let keys = key_collection(&[
            WPD_OBJECT_CONTENT_TYPE,
            WPD_FUNCTIONAL_OBJECT_CATEGORY,
            WPD_STORAGE_DESCRIPTION,
            WPD_OBJECT_NAME,
            WPD_STORAGE_CAPACITY,
            WPD_STORAGE_FREE_SPACE_IN_BYTES,
            WPD_STORAGE_ACCESS_CAPABILITY,
        ])
        .ok()?;
        // SAFETY: COM calls on this thread; strings are read and freed by `take_pwstr`.
        unsafe {
            let values = self.props.GetValues(&hs(object_id), &keys).ok()?;
            if values.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE).ok()?
                != WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT
                || values.GetGuidValue(&WPD_FUNCTIONAL_OBJECT_CATEGORY).ok()?
                    != WPD_FUNCTIONAL_CATEGORY_STORAGE
            {
                return None;
            }
            let text = |key: &PROPERTYKEY| {
                values
                    .GetStringValue(key)
                    .ok()
                    .and_then(|p| take_pwstr(p, MAX_STRING_UNITS))
                    .filter(|s| !s.trim().is_empty())
            };
            let name = text(&WPD_STORAGE_DESCRIPTION)
                .or_else(|| text(&WPD_OBJECT_NAME))
                .unwrap_or_else(|| "Storage".to_owned());
            Some(WpdStorage {
                object_id: object_id.to_owned(),
                name,
                capacity: values
                    .GetUnsignedLargeIntegerValue(&WPD_STORAGE_CAPACITY)
                    .ok(),
                free: values
                    .GetUnsignedLargeIntegerValue(&WPD_STORAGE_FREE_SPACE_IN_BYTES)
                    .ok(),
                access: StorageAccess::from_raw(
                    values
                        .GetUnsignedIntegerValue(&WPD_STORAGE_ACCESS_CAPABILITY)
                        .ok(),
                ),
            })
        }
    }

    fn device_kind(&self) -> WpdKind {
        let Ok(keys) = key_collection(&[WPD_DEVICE_TYPE]) else {
            return WpdKind::Other;
        };
        // SAFETY: COM calls on this thread.
        let ty = unsafe {
            self.props
                .GetValues(WPD_DEVICE_OBJECT_ID, &keys)
                .ok()
                .and_then(|v| v.GetUnsignedIntegerValue(&WPD_DEVICE_TYPE).ok())
        };
        match ty.and_then(|t| i32::try_from(t).ok()) {
            Some(t) if t == WPD_DEVICE_TYPE_PHONE.0 => WpdKind::Phone,
            Some(t) if t == WPD_DEVICE_TYPE_CAMERA.0 => WpdKind::Camera,
            _ => WpdKind::Other,
        }
    }

    /// The storages directly under the device object.
    fn storages(&self) -> Vec<WpdStorage> {
        let mut out = Vec::new();
        // SAFETY: COM calls on this thread. `ids` holds `n` slots; the enumerator fills the first
        // `fetched` with strings that `take_pwstr` frees.
        let ids = unsafe {
            let Ok(enumerator) =
                self.content
                    .EnumObjects(0, WPD_DEVICE_OBJECT_ID, None::<&IPortableDeviceValues>)
            else {
                return out;
            };
            let mut ids: Vec<String> = Vec::new();
            // Bounded: at most MAX_STORAGES objects are looked at.
            while ids.len() < MAX_STORAGES {
                let mut slots = [PWSTR::null(); 8];
                let mut fetched = 0u32;
                let hr = enumerator.Next(&mut slots, &mut fetched);
                if hr.is_err() {
                    break;
                }
                let fetched = (fetched as usize).min(slots.len());
                for slot in &slots[..fetched] {
                    if let Some(id) = take_pwstr(*slot, MAX_STRING_UNITS) {
                        ids.push(id);
                    }
                }
                if fetched < slots.len() {
                    break;
                }
            }
            ids
        };
        for id in ids.iter().take(MAX_STORAGES) {
            if let Some(storage) = self.read_storage(id) {
                out.push(storage);
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------
// list_devices
// ---------------------------------------------------------------------------------------------

/// The portable devices on this machine and their storages. Blocking: opens every device, so it
/// can take seconds. Zero devices is `Ok(vec![])`.
///
/// A device listed in `reuse` with at least one storage is not opened again: its entry is copied
/// as it is, so a poll costs one `GetDevices` while nothing changes. A device in `reuse` with no
/// storages (a locked phone) is opened again, so it shows its storages once unlocked. A storage
/// added to a device already listed (an SD card put in) shows only after it is plugged in again.
pub fn list_devices(reuse: &[WpdDevice]) -> Result<Vec<WpdDevice>> {
    let reuse: Vec<WpdDevice> = reuse
        .iter()
        .filter(|d| !d.storages.is_empty())
        .cloned()
        .collect();
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("wpd-list".into())
        .spawn(move || {
            let _ = tx.send(list_on_this_thread(&reuse));
        })
        .map_err(|e| {
            Error::io(
                IoContext::Path {
                    op: "starting",
                    path: PathBuf::from("portable devices"),
                },
                e,
            )
        })?;
    match rx.recv_timeout(LIST_TIMEOUT) {
        Ok(Ok(devices)) => Ok(devices),
        Ok(Err(e)) => Err(e.into_error("portable devices")),
        Err(_) => Err(
            WpdError::new(Fail::TimedOut, "listing portable devices timed out")
                .into_error("portable devices"),
        ),
    }
}

fn list_on_this_thread(reuse: &[WpdDevice]) -> WResult<Vec<WpdDevice>> {
    let _com = ComGuard::new()?;
    // SAFETY: COM calls on an initialized thread. `GetDevices` is called twice: first for the
    // count, then with a buffer of exactly that many slots (capped at MAX_DEVICES, and the count
    // passed in is the buffer length). The strings it fills in are freed by `take_pwstr`.
    let found: Vec<(String, String, String)> = unsafe {
        let manager: IPortableDeviceManager = com(
            CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER),
            "creating the device manager",
        )?;
        let mut count = 0u32;
        com(
            manager.GetDevices(std::ptr::null_mut(), &mut count),
            "counting devices",
        )?;
        let count = (count as usize).min(MAX_DEVICES);
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut slots = vec![PWSTR::null(); count];
        let mut got = count as u32;
        com(
            manager.GetDevices(slots.as_mut_ptr(), &mut got),
            "listing devices",
        )?;
        let got = (got as usize).min(count);
        let ids: Vec<String> = slots[..got]
            .iter()
            .filter_map(|p| take_pwstr(*p, MAX_STRING_UNITS))
            .collect();
        ids.into_iter()
            .map(|id| {
                let name = read_manager_string(&|buf, len| {
                    manager.GetDeviceFriendlyName(&hs(&id), buf, len)
                })
                .unwrap_or_default();
                let manufacturer = read_manager_string(&|buf, len| {
                    manager.GetDeviceManufacturer(&hs(&id), buf, len)
                })
                .unwrap_or_default();
                (id, name, manufacturer)
            })
            .collect()
    };
    Ok(found
        .into_iter()
        .map(|(id, name, manufacturer)| {
            if let Some(known) = reuse.iter().find(|d| d.id == id) {
                return known.clone();
            }
            let (kind, storages) = match open_device(&id, ACCESS_READ) {
                Ok(ctx) => (ctx.device_kind(), ctx.storages()),
                Err(_) => (WpdKind::Other, Vec::new()),
            };
            let name = if name.is_empty() {
                "Portable device".to_owned()
            } else {
                name
            };
            WpdDevice {
                id,
                name,
                manufacturer,
                kind,
                storages,
            }
        })
        .collect())
}

// ---------------------------------------------------------------------------------------------
// The worker thread and its protocol
// ---------------------------------------------------------------------------------------------

enum Cmd {
    /// Opens an enumerator over the children of an object.
    EnumOpen { parent: String },
    /// Reads up to `max` children and their properties from an enumerator.
    EnumNext { handle: u64, max: usize },
    /// Drops an enumerator.
    EnumClose { handle: u64 },
    /// Streams an object's default resource into `file`, at most `limit` bytes.
    Fetch {
        object_id: String,
        file: File,
        limit: u64,
        expected: Option<u64>,
    },
    /// Makes a folder (opens the writable connection on first use).
    CreateFolder { parent: String, name: String },
    /// Streams a host file into a new object.
    Upload {
        parent: String,
        name: String,
        path: PathBuf,
        size: u64,
        cancel: Arc<AtomicBool>,
    },
    /// Deletes objects (and what is in them).
    Delete { object_ids: Vec<String> },
}

struct Msg {
    cmd: Cmd,
    reply: Option<Sender<Reply>>,
}

enum Reply {
    /// A transfer is alive and has moved this many bytes: resets the caller's timeout.
    Progress(u64),
    /// A folder or file was created; what the device says about it.
    Created(RawObj),
    /// The objects are deleted.
    Deleted,
    Handle(u64),
    Objects {
        items: Vec<RawObj>,
        done: bool,
    },
    Fetched(u64),
    Failed(WpdError),
}

/// What the worker tells `open_storage` once the device is open.
struct Opened {
    storage: Option<WpdStorage>,
    root: Option<RawObj>,
}

fn worker_main(
    device_id: String,
    storage_id: String,
    requests: Receiver<Msg>,
    ready: Sender<WResult<Opened>>,
) {
    // Declared first, dropped last: COM stays initialized until every interface is released.
    let _com = match ComGuard::new() {
        Ok(guard) => guard,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let ctx = match open_device(&device_id, ACCESS_READ) {
        Ok(ctx) => ctx,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let storage = ctx.read_storage(&storage_id);
    let root = ctx.read_object(&storage_id).ok();
    if root.is_none() && storage.is_none() {
        let _ = ready.send(Err(WpdError::new(
            Fail::NotFound,
            "the storage is not on the device",
        )));
        return;
    }
    if ready.send(Ok(Opened { storage, root })).is_err() {
        return;
    }
    let mut listings: HashMap<
        u64,
        windows::Win32::Devices::PortableDevices::IEnumPortableDeviceObjectIDs,
    > = HashMap::new();
    let mut next_handle = 1u64;
    // The connection that may write: opened by the first write command, kept until the end.
    let mut writer: Option<DeviceCtx> = None;
    // Ends when every sender is gone (the last `WpdFs` handle was dropped).
    while let Ok(msg) = requests.recv() {
        let reply = msg.reply;
        let send = |r: Reply| -> bool {
            match &reply {
                Some(tx) => tx.send(r).is_ok(),
                None => true,
            }
        };
        match msg.cmd {
            Cmd::EnumOpen { parent } => {
                if listings.len() >= MAX_OPEN_LISTINGS {
                    send(Reply::Failed(WpdError::new(
                        Fail::Other,
                        "too many folders open at once",
                    )));
                    continue;
                }
                // SAFETY: COM call on this thread; the id string outlives the call.
                let opened = unsafe {
                    ctx.content
                        .EnumObjects(0, &hs(&parent), None::<&IPortableDeviceValues>)
                };
                match com(opened, "listing a folder") {
                    Ok(enumerator) => {
                        let handle = next_handle;
                        next_handle = next_handle.saturating_add(1);
                        listings.insert(handle, enumerator);
                        send(Reply::Handle(handle));
                    }
                    Err(e) => {
                        send(Reply::Failed(e));
                    }
                }
            }
            Cmd::EnumNext { handle, max } => {
                let Some(enumerator) = listings.get(&handle) else {
                    send(Reply::Failed(WpdError::new(
                        Fail::NotFound,
                        "listing closed",
                    )));
                    continue;
                };
                let n = max.clamp(1, CHUNK);
                let mut slots = [PWSTR::null(); CHUNK];
                let mut fetched = 0u32;
                // SAFETY: `slots` has CHUNK slots and `n <= CHUNK` is the count passed; the
                // enumerator writes at most `n` strings and reports how many in `fetched`.
                let hr = unsafe { enumerator.Next(&mut slots[..n], &mut fetched) };
                if hr.is_err() {
                    send(Reply::Failed(WpdError::from_com(
                        &windows::core::Error::from(hr),
                        "reading a folder",
                    )));
                    continue;
                }
                let fetched = (fetched as usize).min(n);
                let mut items = Vec::with_capacity(fetched);
                let mut failure = None;
                for slot in &slots[..fetched] {
                    // Every fetched string is freed, even after a failure.
                    let Some(id) = take_pwstr(*slot, MAX_STRING_UNITS) else {
                        continue;
                    };
                    if failure.is_some() {
                        continue;
                    }
                    match ctx.read_object(&id) {
                        Ok(obj) => items.push(obj),
                        Err(e) if e.fail == Fail::NotConnected => failure = Some(e),
                        // One object that will not answer is listed without details.
                        Err(_) => items.push(RawObj {
                            object_id: id,
                            name: None,
                            is_folder: false,
                            size: None,
                            modified: None,
                        }),
                    }
                }
                match failure {
                    Some(e) => send(Reply::Failed(e)),
                    None => send(Reply::Objects {
                        items,
                        // Only S_FALSE or an empty chunk ends a folder: some MTP drivers return
                        // short chunks before the end.
                        done: hr == windows::Win32::Foundation::S_FALSE || fetched == 0,
                    }),
                };
            }
            Cmd::EnumClose { handle } => {
                listings.remove(&handle);
            }
            Cmd::Fetch {
                object_id,
                file,
                limit,
                expected,
            } => {
                match fetch(&ctx, &object_id, file, limit, expected, &send) {
                    Ok(written) => send(Reply::Fetched(written)),
                    Err(e) => send(Reply::Failed(e)),
                };
            }
            Cmd::CreateFolder { parent, name } => {
                let made = writer_ctx(&mut writer, &device_id)
                    .and_then(|w| create_folder_object(w, &parent, &name));
                match made {
                    Ok(id) => {
                        // Read back through the read connection for the real name and date.
                        let obj = ctx.read_object(&id).unwrap_or(RawObj {
                            object_id: id,
                            name: Some(name),
                            is_folder: true,
                            size: None,
                            modified: None,
                        });
                        send(Reply::Created(obj))
                    }
                    Err(e) => send(Reply::Failed(e)),
                };
            }
            Cmd::Upload {
                parent,
                name,
                path,
                size,
                cancel,
            } => {
                let made = writer_ctx(&mut writer, &device_id)
                    .and_then(|w| upload_object(w, &parent, &name, &path, size, &cancel, &send));
                match made {
                    Ok(id) => {
                        let obj = ctx.read_object(&id).unwrap_or(RawObj {
                            object_id: id,
                            name: Some(name),
                            is_folder: false,
                            size: Some(size),
                            modified: None,
                        });
                        send(Reply::Created(obj))
                    }
                    Err(e) => send(Reply::Failed(e)),
                };
            }
            Cmd::Delete { object_ids } => {
                match writer_ctx(&mut writer, &device_id)
                    .and_then(|w| delete_objects(w, &object_ids, &send))
                {
                    Ok(()) => send(Reply::Deleted),
                    Err(e) => send(Reply::Failed(e)),
                };
            }
        }
    }
    // Enumerators first, then the writer and the read connection (`DeviceCtx::drop` closes
    // each), then COM (`_com`).
    listings.clear();
    drop(writer);
    drop(ctx);
}

/// Streams the default resource of `object_id` into `file`. Every iteration moves at least one
/// byte or ends the loop, and the bytes are capped at `limit`, so the loop is bounded by `limit`.
fn fetch(
    ctx: &DeviceCtx,
    object_id: &str,
    mut file: File,
    limit: u64,
    expected: Option<u64>,
    send: &dyn Fn(Reply) -> bool,
) -> WResult<u64> {
    let mut optimal = 0u32;
    let mut stream: Option<IStream> = None;
    // SAFETY: COM call on this thread; `optimal` and `stream` are live out-parameters.
    let opened = unsafe {
        ctx.resources.GetStream(
            &hs(object_id),
            &WPD_RESOURCE_DEFAULT,
            STGM_READ.0,
            &mut optimal,
            &mut stream,
        )
    };
    com(opened, "opening the file's data")?;
    let stream = stream.ok_or_else(|| WpdError::new(Fail::Other, "the device gave no data"))?;
    let mut buf = vec![0u8; (optimal as usize).clamp(64 * 1024, 1 << 20)];
    let mut total = 0u64;
    loop {
        let mut read = 0u32;
        // SAFETY: `buf` is valid for `buf.len()` bytes (at most 1 MiB, so the cast to u32 is
        // exact) and `read` is a live out-parameter; the stream writes at most `len` bytes.
        let hr = unsafe { stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut read)) };
        if hr.is_err() {
            return Err(WpdError::from_com(
                &windows::core::Error::from(hr),
                "reading the file's data",
            ));
        }
        let read = (read as usize).min(buf.len());
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > limit {
            return Err(WpdError::new(
                Fail::TooLarge,
                "the device sent more than it declared",
            ));
        }
        file.write_all(&buf[..read])
            .map_err(|e| WpdError::new(Fail::Other, format!("writing the copy: {e}")))?;
        // A closed reply channel means the caller gave up: stop reading.
        if !send(Reply::Progress(total)) {
            return Err(WpdError::new(Fail::Other, "the caller stopped waiting"));
        }
    }
    if let Some(expected) = expected
        && total < expected
    {
        return Err(WpdError::new(
            Fail::Other,
            "the device ended the file early",
        ));
    }
    file.flush()
        .map_err(|e| WpdError::new(Fail::Other, format!("writing the copy: {e}")))?;
    Ok(total)
}

// ---------------------------------------------------------------------------------------------
// Writing (worker thread only; every path here follows a user-confirmed write)
// ---------------------------------------------------------------------------------------------

/// The writable connection: opened by the first write command and kept. A failed open leaves
/// the slot empty, so the next write tries again.
fn writer_ctx<'a>(slot: &'a mut Option<DeviceCtx>, device_id: &str) -> WResult<&'a DeviceCtx> {
    if slot.is_none() {
        let opened = open_device(device_id, ACCESS_READ_WRITE).map_err(|e| {
            WpdError::new(
                e.fail,
                format!("the device would not open for writing ({})", e.detail),
            )
        })?;
        *slot = Some(opened);
    }
    slot.as_ref()
        .ok_or_else(|| WpdError::new(Fail::Other, "the device is not open for writing"))
}

/// The values every new object starts with.
fn creation_values(
    parent: &str,
    name: &str,
    content_type: &GUID,
) -> WResult<IPortableDeviceValues> {
    // SAFETY: COM calls on an initialized thread. Each string is an `HSTRING` that lives for
    // the call that reads it (the values object copies it); the key and the GUID are live
    // references.
    unsafe {
        let values: IPortableDeviceValues = com(
            CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER),
            "creating the object values",
        )?;
        com(
            values.SetStringValue(&WPD_OBJECT_PARENT_ID, &hs(parent)),
            "object parent",
        )?;
        com(
            values.SetStringValue(&WPD_OBJECT_NAME, &hs(name)),
            "object name",
        )?;
        com(
            values.SetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME, &hs(name)),
            "object file name",
        )?;
        com(
            values.SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, content_type),
            "object type",
        )?;
        Ok(values)
    }
}

fn create_folder_object(ctx: &DeviceCtx, parent: &str, name: &str) -> WResult<String> {
    let values = creation_values(parent, name, &WPD_CONTENT_TYPE_FOLDER)?;
    let mut id = PWSTR::null();
    // SAFETY: COM call on this thread; `values` is live and `id` is a live out-parameter that
    // the device fills with a CoTaskMemAlloc string, which `take_pwstr` frees.
    let made = unsafe { ctx.content.CreateObjectWithPropertiesOnly(&values, &mut id) };
    com(made, "creating the folder")?;
    take_pwstr(id, MAX_STRING_UNITS)
        .ok_or_else(|| WpdError::new(Fail::Other, "the device did not name the new folder"))
}

/// Reads up to `buf.len()` bytes, looping over short reads; fewer only at the end of the file.
fn fill(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut got = 0;
    // Each pass moves at least one byte or ends the loop.
    while got < buf.len() {
        let n = file.read(&mut buf[got..])?;
        if n == 0 {
            break;
        }
        got += n;
    }
    Ok(got)
}

/// Writes all of `bytes` to `stream`. A write that takes nothing is an error (never a spin).
fn write_all_stream(stream: &IStream, bytes: &[u8]) -> WResult<()> {
    let mut at = 0usize;
    // Each pass writes at least one byte or returns.
    while at < bytes.len() {
        let rest = &bytes[at..];
        // At most 1 MiB per chunk, so the length fits a `u32`.
        let want = u32::try_from(rest.len()).unwrap_or(u32::MAX);
        let mut written = 0u32;
        // SAFETY: `rest` is valid for `want <= rest.len()` bytes; `written` is a live
        // out-parameter; the stream reads at most `want` bytes.
        let hr = unsafe { stream.Write(rest.as_ptr().cast(), want, Some(&mut written)) };
        if hr.is_err() {
            return Err(WpdError::from_com(
                &windows::core::Error::from(hr),
                "writing to the device",
            ));
        }
        if written == 0 || written > want {
            return Err(WpdError::new(Fail::Other, "the device stopped taking data"));
        }
        at += written as usize;
    }
    Ok(())
}

/// Streams `path` into a new object under `parent`. The bytes written never pass `size`; a file
/// that is shorter or longer than `size` is an error. Any error or a cancel reverts the object.
fn upload_object(
    ctx: &DeviceCtx,
    parent: &str,
    name: &str,
    path: &Path,
    size: u64,
    cancel: &AtomicBool,
    send: &dyn Fn(Reply) -> bool,
) -> WResult<String> {
    let mut file = File::open(path)
        .map_err(|e| WpdError::new(Fail::Other, format!("opening {}: {e}", path.display())))?;
    // A generic file type is what the Windows samples use for any file; media types are not
    // needed unless a device refuses it.
    let values = creation_values(parent, name, &WPD_CONTENT_TYPE_GENERIC_FILE)?;
    // SAFETY: COM calls on this thread; `values` is live and the key and GUID are live
    // references.
    unsafe {
        com(
            values.SetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE, size),
            "object size",
        )?;
        com(
            values.SetGuidValue(&WPD_OBJECT_FORMAT, &WPD_OBJECT_FORMAT_UNSPECIFIED),
            "object format",
        )?;
    }
    let mut stream: Option<IStream> = None;
    let mut optimal = 0u32;
    let mut cookie = PWSTR::null();
    // SAFETY: COM call on this thread; every out-parameter is a live local. The cookie is a
    // CoTaskMemAlloc string the device may fill; it is freed right below.
    let created = unsafe {
        ctx.content.CreateObjectWithPropertiesAndData(
            &values,
            &mut stream,
            &mut optimal,
            &mut cookie,
        )
    };
    let _ = take_pwstr(cookie, MAX_STRING_UNITS);
    com(created, "creating the file")?;
    let stream = stream.ok_or_else(|| WpdError::new(Fail::Other, "the device gave no stream"))?;
    let data_stream: IPortableDeviceDataStream = com(stream.cast(), "reading the new file's id")?;
    let mut buf = vec![0u8; (optimal as usize).clamp(64 * 1024, 1 << 20)];
    let copied = (|| -> WResult<()> {
        let mut sent = 0u64;
        // Each pass moves at least one byte or ends the loop; `sent` never passes `size`.
        while sent < size {
            if cancel.load(Ordering::Acquire) {
                return Err(WpdError::new(Fail::Cancelled, "cancelled"));
            }
            let want = usize::try_from(size - sent).map_or(buf.len(), |left| left.min(buf.len()));
            let got = fill(&mut file, &mut buf[..want]).map_err(|e| {
                WpdError::new(Fail::Other, format!("reading {}: {e}", path.display()))
            })?;
            if got == 0 {
                return Err(WpdError::new(
                    Fail::Other,
                    format!("{} got shorter while it was copied", path.display()),
                ));
            }
            write_all_stream(&stream, &buf[..got])?;
            sent += got as u64;
            if !send(Reply::Progress(sent)) {
                return Err(WpdError::new(Fail::Other, "the caller stopped waiting"));
            }
        }
        // The file must end where `size` said it would.
        let mut probe = [0u8; 1];
        let extra = fill(&mut file, &mut probe)
            .map_err(|e| WpdError::new(Fail::Other, format!("reading {}: {e}", path.display())))?;
        if extra != 0 {
            return Err(WpdError::new(
                Fail::Other,
                format!("{} got longer while it was copied", path.display()),
            ));
        }
        Ok(())
    })();
    if let Err(e) = copied {
        // SAFETY: COM call on this thread on a live stream.
        let _ = unsafe { stream.Revert() };
        return Err(e);
    }
    // SAFETY: COM call on this thread on a live stream.
    if let Err(e) = com(unsafe { stream.Commit(STGC_DEFAULT) }, "finishing the file") {
        // SAFETY: as above.
        let _ = unsafe { stream.Revert() };
        return Err(e);
    }
    // SAFETY: COM call on this thread; the id is a CoTaskMemAlloc string that `take_pwstr`
    // frees.
    let id = com(
        unsafe { data_stream.GetObjectID() },
        "reading the new file's id",
    )?;
    take_pwstr(id, MAX_STRING_UNITS)
        .ok_or_else(|| WpdError::new(Fail::Other, "the device did not name the new file"))
}

/// A PROPVARIANT holding `text` as VT_LPWSTR, which is what a WPD object id collection takes.
fn lpwstr_variant(text: &str) -> WResult<PROPVARIANT> {
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = units
        .len()
        .checked_mul(2)
        .ok_or_else(|| WpdError::new(Fail::Other, "object id too long"))?;
    // SAFETY: `CoTaskMemAlloc` returns `bytes` writable bytes or null (checked). The copy is
    // `units.len()` u16 values into that block, which is exactly `bytes` long and does not
    // overlap `units`. The block is then owned by the PROPVARIANT, whose `Drop` calls
    // `PropVariantClear`, and that frees a VT_LPWSTR with `CoTaskMemFree`: freed exactly once.
    unsafe {
        let block = CoTaskMemAlloc(bytes).cast::<u16>();
        if block.is_null() {
            return Err(WpdError::new(Fail::Other, "out of memory"));
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), block, units.len());
        let mut variant = PROPVARIANT::default();
        let inner = &mut *variant.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = PWSTR(block);
        Ok(variant)
    }
}

/// Why a delete call failed: the HRESULT (to spot "recursion not supported") and the error.
struct DeleteFail {
    code: i32,
    error: WpdError,
}

impl DeleteFail {
    fn from_code(code: i32) -> Self {
        let e = windows::core::Error::from(HRESULT(code));
        Self {
            code,
            error: WpdError::from_com(&e, "deleting"),
        }
    }

    fn other(error: WpdError) -> Self {
        Self { code: 0, error }
    }

    /// E_INVALIDARG or HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED): the device cannot delete a
    /// folder with what is in it.
    fn recursion_refused(&self) -> bool {
        self.code == E_INVALIDARG.0 || self.code == 0x8007_0032_u32 as i32
    }
}

/// One `Delete` call on `ids`. S_FALSE means some items failed: the per-item results say which.
fn delete_call(
    ctx: &DeviceCtx,
    ids: &[String],
    options: u32,
) -> std::result::Result<(), DeleteFail> {
    // SAFETY: COM call on this thread on an initialized apartment.
    let collection: IPortableDevicePropVariantCollection = unsafe {
        com(
            CoCreateInstance(
                &PortableDevicePropVariantCollection,
                None,
                CLSCTX_INPROC_SERVER,
            ),
            "creating the delete list",
        )
        .map_err(DeleteFail::other)?
    };
    for id in ids {
        let variant = lpwstr_variant(id).map_err(DeleteFail::other)?;
        // SAFETY: `variant` is a live PROPVARIANT for the duration of the call; the collection
        // copies it, and `variant` is cleared when it drops.
        let added = unsafe { collection.Add(&variant) };
        com(added, "adding to the delete list").map_err(DeleteFail::other)?;
    }
    let mut results: Option<IPortableDevicePropVariantCollection> = None;
    // SAFETY: COM call on this thread; `collection` and `results` are live.
    let called = unsafe { ctx.content.Delete(options, &collection, &mut results) };
    if let Err(e) = called {
        return Err(DeleteFail {
            code: e.code().0,
            error: WpdError::from_com(&e, "deleting"),
        });
    }
    let Some(results) = results else {
        return Ok(());
    };
    let mut count = 0u32;
    // SAFETY: COM call on this thread; `count` is a live out-parameter.
    if unsafe { results.GetCount(&raw mut count) }.is_err() {
        return Ok(());
    }
    // Bounded by the number of items asked for.
    for index in 0..count.min(u32::try_from(ids.len()).unwrap_or(u32::MAX)) {
        let mut item = PROPVARIANT::default();
        // SAFETY: COM call on this thread; `item` is a live PROPVARIANT the call fills in and
        // that clears itself on drop. The `scode` field is read only when `vt` says VT_ERROR.
        let code = unsafe {
            if results.GetAt(index, &raw mut item).is_err() {
                continue;
            }
            if item.vt() == VT_ERROR {
                item.Anonymous.Anonymous.Anonymous.scode
            } else {
                0
            }
        };
        if code < 0 {
            return Err(DeleteFail::from_code(code));
        }
    }
    Ok(())
}

/// The ids of the children of folder `id`, at most `MAX_CHILDREN`.
fn children_of(ctx: &DeviceCtx, id: &str) -> WResult<Vec<String>> {
    let mut out = Vec::new();
    // SAFETY: COM calls on this thread. `slots` holds CHUNK slots and is the buffer passed; the
    // enumerator fills the first `fetched` with strings that `take_pwstr` frees.
    unsafe {
        let enumerator = com(
            ctx.content
                .EnumObjects(0, &hs(id), None::<&IPortableDeviceValues>),
            "listing a folder to delete",
        )?;
        // Each pass fetches at least one object or ends; at most MAX_CHILDREN are kept.
        loop {
            let mut slots = [PWSTR::null(); CHUNK];
            let mut fetched = 0u32;
            let hr = enumerator.Next(&mut slots, &mut fetched);
            if hr.is_err() {
                return Err(WpdError::from_com(
                    &windows::core::Error::from(hr),
                    "listing a folder to delete",
                ));
            }
            let fetched = (fetched as usize).min(CHUNK);
            for slot in &slots[..fetched] {
                if let Some(child) = take_pwstr(*slot, MAX_STRING_UNITS)
                    && out.len() < MAX_CHILDREN
                {
                    out.push(child);
                }
            }
            if fetched == 0 || hr == windows::Win32::Foundation::S_FALSE {
                break;
            }
            if out.len() >= MAX_CHILDREN {
                return Err(WpdError::new(
                    Fail::TooLarge,
                    "a folder to delete has too many entries",
                ));
            }
        }
    }
    Ok(out)
}

/// Deletes `id` and what is in it one object at a time, children first.
fn delete_tree(
    ctx: &DeviceCtx,
    id: &str,
    depth: usize,
    budget: &mut usize,
    send: &dyn Fn(Reply) -> bool,
) -> WResult<()> {
    if depth > MAX_TREE_DEPTH || *budget == 0 {
        return Err(WpdError::new(
            Fail::TooLarge,
            "the folder to delete is too large",
        ));
    }
    *budget -= 1;
    if ctx.read_object(id).is_ok_and(|o| o.is_folder) {
        for child in children_of(ctx, id)? {
            delete_tree(ctx, &child, depth + 1, budget, send)?;
        }
    }
    delete_call(
        ctx,
        std::slice::from_ref(&id.to_owned()),
        PORTABLE_DEVICE_DELETE_NO_RECURSION.0 as u32,
    )
    .map_err(|f| f.error)?;
    // Keeps the caller's timeout alive on a long tree.
    if !send(Reply::Progress(0)) {
        return Err(WpdError::new(Fail::Other, "the caller stopped waiting"));
    }
    Ok(())
}

/// Deletes `ids` with recursion; a device that refuses recursion gets a depth-first delete.
fn delete_objects(ctx: &DeviceCtx, ids: &[String], send: &dyn Fn(Reply) -> bool) -> WResult<()> {
    match delete_call(ctx, ids, PORTABLE_DEVICE_DELETE_WITH_RECURSION.0 as u32) {
        Ok(()) => Ok(()),
        Err(f) if f.recursion_refused() => {
            let mut budget = MAX_NODES;
            for id in ids {
                delete_tree(ctx, id, 0, &mut budget, send)?;
            }
            Ok(())
        }
        Err(f) => Err(f.error),
    }
}

/// The caller's side of the channel to one device's worker.
struct Link {
    tx: Sender<Msg>,
    dead: AtomicBool,
    /// For error messages.
    label: String,
}

impl Link {
    fn dead_error(&self) -> Error {
        WpdError::new(Fail::NotConnected, "the device is not responding").into_error(&self.label)
    }

    /// Sends `cmd` and waits for its answer. Progress messages restart the wait.
    fn request(&self, cmd: Cmd) -> Result<Reply> {
        self.request_op(cmd, "reading", &mut |_| {})
    }

    /// `request` for a write: errors say `op`, and `on_progress` hears every byte count a
    /// transfer reports.
    fn request_op(
        &self,
        cmd: Cmd,
        op: &'static str,
        on_progress: &mut dyn FnMut(u64),
    ) -> Result<Reply> {
        if self.dead.load(Ordering::Acquire) {
            return Err(self.dead_error());
        }
        let (reply_tx, reply_rx) = mpsc::channel();
        let sent = self.tx.send(Msg {
            cmd,
            reply: Some(reply_tx),
        });
        if sent.is_err() {
            self.dead.store(true, Ordering::Release);
            return Err(self.dead_error());
        }
        loop {
            match reply_rx.recv_timeout(REQUEST_TIMEOUT) {
                Ok(Reply::Progress(bytes)) => on_progress(bytes),
                Ok(Reply::Failed(e)) => {
                    if e.fail == Fail::NotConnected {
                        self.dead.store(true, Ordering::Release);
                    }
                    return Err(e.into_error_op(&self.label, op));
                }
                Ok(other) => return Ok(other),
                Err(RecvTimeoutError::Timeout) => {
                    self.dead.store(true, Ordering::Release);
                    return Err(WpdError::new(Fail::TimedOut, "the device did not answer")
                        .into_error_op(&self.label, op));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.dead.store(true, Ordering::Release);
                    return Err(self.dead_error());
                }
            }
        }
    }

    /// Tells the worker something and does not wait.
    fn post(&self, cmd: Cmd) {
        let _ = self.tx.send(Msg { cmd, reply: None });
    }
}

// ---------------------------------------------------------------------------------------------
// WpdFs
// ---------------------------------------------------------------------------------------------

/// A copy of one object spooled into the cache folder. The file is deleted when the last reader
/// lets go.
struct Spooled {
    source: Option<FileSource>,
    path: PathBuf,
    size: u64,
    live_bytes: Arc<AtomicU64>,
}

impl BlockSource for Spooled {
    fn len(&self) -> u64 {
        self.size
    }

    fn sector_size(&self) -> u32 {
        512
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        match &self.source {
            Some(source) => source.read_at(offset, buf),
            None => Err(Error::NotFound { node: 0 }),
        }
    }
}

impl Drop for Spooled {
    fn drop(&mut self) {
        // Close the handle before deleting the file.
        self.source = None;
        let _ = std::fs::remove_file(&self.path);
        self.live_bytes.fetch_sub(self.size, Ordering::AcqRel);
    }
}

/// Process-wide counter that keeps spooled file names apart.
static SPOOL_SEQUENCE: AtomicU64 = AtomicU64::new(1);

struct Inner {
    link: Link,
    label: String,
    capacity: Option<u64>,
    free: Option<u64>,
    /// What the storage allows (writes and deletes are refused before the device is asked).
    access: StorageAccess,
    nodes: Mutex<Interner>,
    folders: Mutex<FolderCache>,
    cache: Arc<ExtractionCache>,
    /// Bytes of spooled copies that are still open.
    live_bytes: Arc<AtomicU64>,
    /// Spooled copies by (node, size, modified nanos), so a second open shares the first.
    open_files: Mutex<HashMap<(u64, u64, i64), Weak<Spooled>>>,
}

impl Inner {
    fn nodes(&self) -> std::sync::MutexGuard<'_, Interner> {
        self.nodes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn rec(&self, node: NodeId) -> Result<NodeRec> {
        self.nodes()
            .get(node)
            .cloned()
            .ok_or(Error::NotFound { node: node.0 })
    }

    fn folder_rec(&self, dir: NodeId) -> Result<NodeRec> {
        let rec = self.rec(dir)?;
        if rec.kind == NodeKind::Directory {
            Ok(rec)
        } else {
            Err(Error::NotADirectory { node: dir.0 })
        }
    }
}

/// One storage of a phone or camera, read-only.
pub struct WpdFs {
    inner: Arc<Inner>,
}

/// Opens one storage of a device as a filesystem. Blocking (opening a phone can take seconds).
///
/// File contents are spooled into `cache`'s folder, `cache.cap_bytes()` at most at a time, and
/// deleted when the returned source is dropped.
pub fn open_storage(
    device_id: &str,
    storage_object_id: &str,
    label: String,
    cache: Arc<ExtractionCache>,
) -> Result<Arc<WpdFs>> {
    let (tx, rx) = mpsc::channel::<Msg>();
    let (ready_tx, ready_rx) = mpsc::channel();
    let device = device_id.to_owned();
    let storage = storage_object_id.to_owned();
    std::thread::Builder::new()
        .name("wpd-device".into())
        .spawn(move || worker_main(device, storage, rx, ready_tx))
        .map_err(|e| {
            Error::io(
                IoContext::Path {
                    op: "starting",
                    path: PathBuf::from(&label),
                },
                e,
            )
        })?;
    let opened = match ready_rx.recv_timeout(REQUEST_TIMEOUT) {
        Ok(Ok(opened)) => opened,
        Ok(Err(e)) => return Err(e.into_error(&label)),
        Err(_) => {
            return Err(WpdError::new(Fail::TimedOut, "the device did not open").into_error(&label));
        }
    };
    let root = NodeRec {
        object_id: storage_object_id.to_owned(),
        name: label.clone(),
        kind: NodeKind::Directory,
        size: None,
        modified: opened.root.as_ref().and_then(|r| r.modified),
    };
    let (capacity, free, access) = opened
        .storage
        .map_or((None, None, StorageAccess::Unknown), |s| {
            (s.capacity, s.free, s.access)
        });
    Ok(Arc::new(WpdFs {
        inner: Arc::new(Inner {
            link: Link {
                tx,
                dead: AtomicBool::new(false),
                label: label.clone(),
            },
            label,
            capacity,
            free,
            access,
            nodes: Mutex::new(Interner::new(root, MAX_NODES)),
            folders: Mutex::new(FolderCache::default()),
            cache,
            live_bytes: Arc::new(AtomicU64::new(0)),
            open_files: Mutex::new(HashMap::new()),
        }),
    }))
}

impl WpdFs {
    /// The whole listing of `dir` as folded name to node, from the cache or by listing it.
    fn listing(&self, dir: NodeId) -> Result<Arc<HashMap<String, NodeId>>> {
        {
            let folders = self
                .inner
                .folders
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(found) = folders.get(dir) {
                return Ok(found);
            }
        }
        let mut stream = self.read_dir(dir)?;
        let mut batch = DirBatch::new();
        // A listing ends: the stream stops at MAX_CHILDREN and every call that is not the last
        // delivers at least one entry.
        loop {
            batch.clear();
            if stream.next_batch(&mut batch, CHUNK)? == DirProgress::Done {
                break;
            }
        }
        drop(stream);
        let folders = self
            .inner
            .folders
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        folders.get(dir).ok_or(Error::NotFound { node: dir.0 })
    }
}

/// How a copy to a device is going, for the progress callback of [`WpdFs::copy_in`].
#[allow(dead_code)] // The copy-to-device action is the next part.
pub struct CopyInProgress<'a> {
    /// Bytes of file data sent so far.
    pub bytes_done: u64,
    /// Bytes of file data in the whole copy.
    pub total_bytes: u64,
    /// Files finished.
    pub files_done: u64,
    /// The name being copied (as it is on the device).
    pub current: &'a str,
}

/// What [`WpdFs::copy_in`] did.
#[derive(Debug, Default)]
#[allow(dead_code)] // The copy-to-device action is the next part.
pub struct CopyInReport {
    /// The top-level names as created on the device.
    pub names: Vec<String>,
    /// Files copied.
    pub files: u64,
    /// Folders created.
    pub folders: u64,
    /// Bytes of file data copied.
    pub bytes: u64,
    /// Symlinks, reparse points and special files left out.
    pub skipped_links: u64,
    /// Items left out because a device cannot take their name.
    pub skipped_names: u64,
}

#[allow(dead_code)] // The copy, New folder and Delete actions are the next part.
impl WpdFs {
    /// True when the storage takes new files and folders. A device that does not say counts as
    /// writable (many phones omit the property and still accept files).
    pub fn writable(&self) -> bool {
        self.inner.access.writable()
    }

    /// True when objects can be deleted (same rule for a device that does not say).
    pub fn can_delete(&self) -> bool {
        self.inner.access.can_delete()
    }

    fn check_writable(&self) -> Result<()> {
        if self.writable() {
            Ok(())
        } else {
            Err(Error::unsupported(format!(
                "{} is read-only",
                self.inner.label
            )))
        }
    }

    fn name_error(&self, name: &str, why: &str) -> Error {
        Error::unsupported(format!(
            "\"{name}\" cannot be used on {}: {why}",
            self.inner.label
        ))
    }

    /// Remembers a created object as a node.
    fn intern_created(&self, obj: &RawObj, fallback: &str) -> Option<NodeId> {
        let mut taken = NameSet::new();
        let name = display_name(obj.name.as_deref().or(Some(fallback)), &mut taken);
        self.inner.nodes().intern(NodeRec {
            object_id: obj.object_id.clone(),
            name,
            kind: if obj.is_folder {
                NodeKind::Directory
            } else {
                NodeKind::File
            },
            size: obj.size,
            modified: obj.modified,
        })
    }

    fn forget_listing(&self, dir: NodeId) {
        self.inner
            .folders
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(dir);
    }

    /// Makes the folder `name` in `dir`. Blocking: never from the UI thread. Refuses a name the
    /// device cannot take and a name already in use.
    pub fn create_folder(&self, dir: NodeId, name: &str) -> Result<NodeId> {
        self.check_writable()?;
        let parent = self.inner.folder_rec(dir)?;
        check_device_name(name).map_err(|why| self.name_error(name, why))?;
        if self.listing(dir)?.contains_key(&fold(name)) {
            return Err(Error::io(
                IoContext::Path {
                    op: "creating",
                    path: PathBuf::from(&self.inner.label).join(name),
                },
                io::Error::new(io::ErrorKind::AlreadyExists, "the name is already in use"),
            ));
        }
        let reply = self.inner.link.request_op(
            Cmd::CreateFolder {
                parent: parent.object_id,
                name: name.to_owned(),
            },
            "creating",
            &mut |_| {},
        );
        self.forget_listing(dir);
        let Reply::Created(obj) = reply? else {
            return Err(self.inner.link.dead_error());
        };
        self.intern_created(&obj, name)
            .ok_or_else(|| limit_error("objects on one device", MAX_NODES as u64))
    }

    /// Copies host files and folders into `dir`. Blocking: never from the UI thread.
    ///
    /// The host tree is walked and bounded first, so nothing is written for a tree that is too
    /// large. A top-level name already in `dir` gets a free "name (2)"; nothing is overwritten
    /// (there is no undo on a device). `progress` hears bytes after every chunk; returning false
    /// cancels: the file being sent is reverted, items already copied stay, and the result is
    /// `Error::Cancelled`.
    pub fn copy_in(
        &self,
        dir: NodeId,
        sources: &[PathBuf],
        progress: &dyn Fn(CopyInProgress<'_>) -> bool,
    ) -> Result<CopyInReport> {
        self.check_writable()?;
        let target = self.inner.folder_rec(dir)?;
        let plan = plan_sources(
            sources,
            PlanLimits {
                max_children: MAX_CHILDREN,
                max_total: MAX_NODES,
                max_depth: MAX_TREE_DEPTH,
            },
        )?;
        let listing = self.listing(dir)?;
        let mut taken: HashSet<String> = listing.keys().cloned().collect();
        let mut names = Vec::with_capacity(plan.items.len());
        for item in &plan.items {
            if item.parent.is_some() {
                names.push(item.name.clone());
                continue;
            }
            let name = free_name(&taken, &item.name)
                .ok_or_else(|| limit_error("tries for a free name", u64::from(MAX_NAME_TRIES)))?;
            taken.insert(fold(&name));
            names.push(name);
        }
        let result = self.run_copy(&target.object_id, &plan, &names, progress);
        // Whatever was written, the folder must be listed again.
        self.forget_listing(dir);
        result
    }

    fn run_copy(
        &self,
        target: &str,
        plan: &Plan,
        names: &[String],
        progress: &dyn Fn(CopyInProgress<'_>) -> bool,
    ) -> Result<CopyInReport> {
        let link = &self.inner.link;
        let mut report = CopyInReport {
            skipped_links: plan.skipped_links,
            skipped_names: plan.skipped_names,
            ..CopyInReport::default()
        };
        // The device's object id of every planned folder (empty for a file).
        let mut object_ids: Vec<String> = Vec::with_capacity(plan.items.len());
        let mut done = 0u64;
        for (item, name) in plan.items.iter().zip(names) {
            let report_progress = |bytes_done: u64, files_done: u64| {
                progress(CopyInProgress {
                    bytes_done,
                    total_bytes: plan.bytes,
                    files_done,
                    current: name,
                })
            };
            if !report_progress(done, report.files) {
                return Err(Error::Cancelled);
            }
            let parent = match item.parent {
                None => target.to_owned(),
                Some(p) => object_ids
                    .get(p)
                    .cloned()
                    .ok_or_else(|| link.dead_error())?,
            };
            let created = if item.is_dir {
                let reply = link.request_op(
                    Cmd::CreateFolder {
                        parent,
                        name: name.clone(),
                    },
                    "writing",
                    &mut |_| {},
                )?;
                let Reply::Created(obj) = reply else {
                    return Err(link.dead_error());
                };
                object_ids.push(obj.object_id.clone());
                report.folders += 1;
                obj
            } else {
                let cancel = Arc::new(AtomicBool::new(false));
                let stopped = std::cell::Cell::new(false);
                let base = done;
                let files_done = report.files;
                let reply = link.request_op(
                    Cmd::Upload {
                        parent,
                        name: name.clone(),
                        path: item.path.clone(),
                        size: item.size,
                        cancel: Arc::clone(&cancel),
                    },
                    "writing",
                    &mut |sent| {
                        if !report_progress(base.saturating_add(sent), files_done) {
                            stopped.set(true);
                            cancel.store(true, Ordering::Release);
                        }
                    },
                )?;
                if stopped.get() {
                    return Err(Error::Cancelled);
                }
                let Reply::Created(obj) = reply else {
                    return Err(link.dead_error());
                };
                object_ids.push(String::new());
                done = done.saturating_add(item.size);
                report.files += 1;
                obj
            };
            if item.parent.is_none() {
                // A full table only means the folder is found by listing instead.
                let _ = self.intern_created(&created, name);
                report.names.push(name.clone());
            }
        }
        report.bytes = done;
        Ok(report)
    }

    /// Deletes `nodes` and what is in them. There is no undo on a device: the app asks first.
    /// Blocking: never from the UI thread. Refuses the storage root.
    pub fn delete(&self, nodes: &[NodeId]) -> Result<()> {
        if nodes.is_empty() {
            return Ok(());
        }
        if !self.can_delete() {
            return Err(Error::unsupported(format!(
                "{} does not allow deleting",
                self.inner.label
            )));
        }
        let mut seen = HashSet::new();
        let mut unique = Vec::with_capacity(nodes.len());
        let mut object_ids = Vec::with_capacity(nodes.len());
        for &node in nodes {
            if node == self.root() {
                return Err(Error::unsupported("the storage itself cannot be deleted"));
            }
            let rec = self.inner.rec(node)?;
            if seen.insert(node.0) {
                unique.push(node);
                object_ids.push(rec.object_id);
            }
        }
        let reply = self
            .inner
            .link
            .request_op(Cmd::Delete { object_ids }, "deleting", &mut |_| {});
        let mut folders = self
            .inner
            .folders
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match reply {
            Ok(Reply::Deleted) => {
                let mut table = self.inner.nodes();
                for &node in &unique {
                    table.remove(node);
                }
                folders.forget_nodes(&unique);
                Ok(())
            }
            Ok(_) => {
                folders.clear();
                Err(self.inner.link.dead_error())
            }
            Err(e) => {
                // Some of the objects may be gone: every listing is read again.
                folders.clear();
                Err(e)
            }
        }
    }
}

impl FileSystem for WpdFs {
    fn info(&self) -> VolumeInfo {
        let mut info = VolumeInfo::new(self.inner.label.clone());
        info.format = Some("MTP");
        info.total_bytes = self.inner.capacity;
        info.free_bytes = self.inner.free;
        info
    }

    fn root(&self) -> NodeId {
        NodeId(1)
    }

    fn metadata(&self, node: NodeId) -> Result<Metadata> {
        let rec = self.inner.rec(node)?;
        // `Metadata` is `non_exhaustive`: the host's answer for a folder is the way to get one.
        let template =
            NativeFs::new(std::env::temp_dir(), "Volume").and_then(|fs| fs.metadata(fs.root()))?;
        let mut md = template;
        md.node = node;
        md.kind = rec.kind;
        md.size = if rec.kind == NodeKind::Directory {
            None
        } else {
            rec.size
        };
        md.resource_size = None;
        md.created = None;
        md.modified = rec.modified;
        md.accessed = None;
        md.flags = EntryFlags::EMPTY;
        md.link_target = None;
        md.finder_codes = None;
        md.owner = None;
        md.attributes = None;
        md.finder_info = None;
        Ok(md)
    }

    fn lookup(&self, dir: NodeId, name: &str) -> Result<Option<NodeId>> {
        self.inner.folder_rec(dir)?;
        let listing = self.listing(dir)?;
        Ok(listing.get(&fold(name)).copied())
    }

    fn read_dir(&self, dir: NodeId) -> Result<Box<dyn DirStream>> {
        let rec = self.inner.folder_rec(dir)?;
        Ok(Box::new(WpdDir {
            inner: Arc::clone(&self.inner),
            dir,
            parent_object: rec.object_id,
            handle: None,
            names: NameSet::new(),
            seen: 0,
            collected: Vec::new(),
            finished: false,
        }))
    }

    fn open(&self, node: NodeId, stream: Stream) -> Result<Arc<dyn BlockSource>> {
        if stream != Stream::Data {
            return Err(Error::NoSuchStream { node: node.0 });
        }
        let inner = &self.inner;
        let rec = inner.rec(node)?;
        if rec.kind == NodeKind::Directory {
            return Err(Error::IsADirectory { node: node.0 });
        }
        let cap = inner.cache.cap_bytes();
        let declared = rec.size;
        if declared.is_some_and(|s| s > cap) {
            return Err(limit_error(
                "bytes of one file in the extraction cache",
                cap,
            ));
        }
        let key = (
            node.0,
            declared.unwrap_or(u64::MAX),
            rec.modified.map_or(0, Timestamp::unix_nanos),
        );
        {
            let open = inner
                .open_files
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(shared) = open.get(&key).and_then(Weak::upgrade) {
                return Ok(shared);
            }
        }
        // Spooled copies that are still open count against the cap (a closed one is deleted).
        let live = inner.live_bytes.load(Ordering::Acquire);
        let want = declared.unwrap_or(0);
        if live.saturating_add(want) > cap {
            return Err(limit_error(
                "bytes of open files in the extraction cache",
                cap,
            ));
        }
        let sequence = SPOOL_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = inner.cache.dir().join(format!(
            "{SPOOL_PREFIX}{}-{sequence:x}.bin",
            std::process::id()
        ));
        let file = File::create(&path).map_err(|e| {
            Error::io(
                IoContext::Path {
                    op: "creating",
                    path: path.clone(),
                },
                e,
            )
        })?;
        // The cut-off: the declared size plus a margin, or what is left of the cap.
        let limit = declared
            .map_or(cap.saturating_sub(live), |s| s.saturating_add(SIZE_MARGIN))
            .min(cap.saturating_sub(live).saturating_add(SIZE_MARGIN));
        let result = inner.link.request(Cmd::Fetch {
            object_id: rec.object_id,
            file,
            limit,
            expected: declared,
        });
        let written = match result {
            Ok(Reply::Fetched(n)) => n,
            Ok(_) => {
                let _ = std::fs::remove_file(&path);
                return Err(inner.link.dead_error());
            }
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        };
        let source = match FileSource::open(&path) {
            Ok(source) => source,
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        };
        inner.live_bytes.fetch_add(written, Ordering::AcqRel);
        let spooled = Arc::new(Spooled {
            source: Some(source),
            path,
            size: written,
            live_bytes: Arc::clone(&inner.live_bytes),
        });
        let mut open = inner
            .open_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        open.retain(|_, weak| weak.strong_count() > 0);
        open.insert(key, Arc::downgrade(&spooled));
        Ok(spooled)
    }
}

/// A folder listing in progress. One call to `next_batch` is one round trip to the device, at
/// most [`CHUNK`] objects, so the first page reaches the caller before the folder is done.
struct WpdDir {
    inner: Arc<Inner>,
    dir: NodeId,
    parent_object: String,
    handle: Option<u64>,
    names: NameSet,
    seen: usize,
    collected: Vec<(String, NodeId)>,
    finished: bool,
}

impl WpdDir {
    fn close(&mut self) {
        self.finished = true;
        if let Some(handle) = self.handle.take() {
            self.inner.link.post(Cmd::EnumClose { handle });
        }
    }

    fn step(&mut self, out: &mut DirBatch, max: usize) -> Result<DirProgress> {
        let handle = match self.handle {
            Some(handle) => handle,
            None => {
                let reply = self.inner.link.request(Cmd::EnumOpen {
                    parent: self.parent_object.clone(),
                })?;
                let Reply::Handle(handle) = reply else {
                    return Err(self.inner.link.dead_error());
                };
                self.handle = Some(handle);
                handle
            }
        };
        let reply = self.inner.link.request(Cmd::EnumNext {
            handle,
            max: max.min(CHUNK),
        })?;
        let Reply::Objects { items, done } = reply else {
            return Err(self.inner.link.dead_error());
        };
        for item in items {
            if self.seen >= MAX_CHILDREN {
                return Err(limit_error("children in one folder", MAX_CHILDREN as u64));
            }
            self.seen += 1;
            let name = display_name(item.name.as_deref(), &mut self.names);
            let kind = if item.is_folder {
                NodeKind::Directory
            } else {
                NodeKind::File
            };
            let node = self
                .inner
                .nodes()
                .intern(NodeRec {
                    object_id: item.object_id,
                    name: name.clone(),
                    kind,
                    size: item.size,
                    modified: item.modified,
                })
                .ok_or_else(|| limit_error("objects on one device", MAX_NODES as u64))?;
            out.push(DirEntry {
                node,
                name: &name,
                kind,
                size: item.size,
                resource_size: None,
                modified: item.modified,
                flags: EntryFlags::EMPTY,
            });
            self.collected.push((name, node));
        }
        if done {
            self.inner
                .folders
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .put(self.dir, &self.collected);
            self.collected = Vec::new();
            self.close();
            return Ok(DirProgress::Done);
        }
        Ok(DirProgress::More)
    }
}

impl DirStream for WpdDir {
    fn next_batch(&mut self, out: &mut DirBatch, max: usize) -> Result<DirProgress> {
        if self.finished {
            return Ok(DirProgress::Done);
        }
        if max == 0 {
            return Ok(DirProgress::More);
        }
        let result = self.step(out, max);
        if result.is_err() {
            self.close();
        }
        result
    }
}

impl Drop for WpdDir {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(id: &str) -> NodeRec {
        NodeRec {
            object_id: id.to_owned(),
            name: id.to_owned(),
            kind: NodeKind::File,
            size: Some(1),
            modified: None,
        }
    }

    #[test]
    fn names_are_clean_and_unique() {
        let mut taken = NameSet::new();
        let a = display_name(Some("IMG:1?.jpg"), &mut taken);
        let b = display_name(Some("img_1_.JPG"), &mut taken);
        let c = display_name(Some("CON"), &mut taken);
        let d = display_name(None, &mut taken);
        let e = display_name(Some("  "), &mut taken);
        let f = display_name(Some(".."), &mut taken);
        assert_eq!(a, "IMG_1_.jpg");
        assert_ne!(fold(&a), fold(&b), "{a} and {b} must differ");
        assert_eq!(c, "_CON");
        assert_eq!(d, "Unnamed");
        assert_ne!(d, e);
        assert!(!f.is_empty() && f != "..");
        let long = display_name(Some(&"x".repeat(5_000)), &mut taken);
        assert!(long.chars().count() <= 255);
    }

    #[test]
    fn interner_is_bounded_and_stable() {
        let mut nodes = Interner::new(rec("root"), 3);
        let a = nodes.intern(rec("a")).unwrap();
        let b = nodes.intern(rec("b")).unwrap();
        assert_ne!(a, b);
        assert_eq!(nodes.intern(rec("c")), None, "the table is full");
        // A known id keeps its node and takes the new facts, even when full.
        let mut again = rec("a");
        again.size = Some(9);
        assert_eq!(nodes.intern(again), Some(a));
        assert_eq!(nodes.get(a).unwrap().size, Some(9));
        assert_eq!(nodes.get(NodeId(1)).unwrap().object_id, "root");
        assert!(nodes.get(NodeId(0)).is_none());
        assert!(nodes.get(NodeId(99)).is_none());
    }

    #[test]
    fn ole_dates() {
        // 1970-01-01 is OLE day 25569.
        assert_eq!(ole_date_to_timestamp(25_569.0).unwrap().unix_seconds(), 0);
        assert_eq!(
            ole_date_to_timestamp(25_570.5).unwrap().unix_seconds(),
            129_600
        );
        assert!(ole_date_to_timestamp(f64::NAN).is_none());
        assert!(ole_date_to_timestamp(f64::INFINITY).is_none());
        assert!(ole_date_to_timestamp(1e18).is_none());
    }

    #[test]
    fn folder_cache_is_bounded() {
        let mut cache = FolderCache::default();
        for i in 0..(MAX_CACHED_FOLDERS as u64 + 10) {
            cache.put(NodeId(i + 1), &[("A.txt".to_owned(), NodeId(1000 + i))]);
        }
        assert_eq!(cache.maps.len(), MAX_CACHED_FOLDERS);
        assert!(cache.get(NodeId(1)).is_none());
        let last = cache.get(NodeId(MAX_CACHED_FOLDERS as u64 + 10)).unwrap();
        assert!(last.contains_key("a.txt"));
    }

    #[test]
    fn device_names_are_checked() {
        assert!(check_device_name("IMG_0001.jpg").is_ok());
        assert!(check_device_name("Ferien 2026 (2)").is_ok());
        for bad in [
            "",
            "   ",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a:b",
            "a*",
            "a?",
            "a\"b",
            "<a>",
            "a|b",
            "tab\there",
            "nul\0",
            "bell\x07",
        ] {
            assert!(check_device_name(bad).is_err(), "{bad:?} must be refused");
        }
        assert!(check_device_name(&"x".repeat(255)).is_ok());
        assert!(check_device_name(&"x".repeat(256)).is_err());
        // 128 astral characters are 256 UTF-16 units.
        assert!(check_device_name(&"\u{1F600}".repeat(128)).is_err());
        assert!(check_device_name(&"\u{1F600}".repeat(127)).is_ok());
    }

    #[test]
    fn free_names_count_up_before_the_extension() {
        let mut taken: HashSet<String> = HashSet::new();
        assert_eq!(free_name(&taken, "a.txt").as_deref(), Some("a.txt"));
        taken.insert(fold("a.txt"));
        assert_eq!(free_name(&taken, "A.TXT").as_deref(), Some("A (2).TXT"));
        taken.insert(fold("a (2).txt"));
        assert_eq!(free_name(&taken, "a.txt").as_deref(), Some("a (3).txt"));
        taken.insert(fold("folder"));
        assert_eq!(free_name(&taken, "folder").as_deref(), Some("folder (2)"));
        // A leading dot is not an extension.
        taken.insert(fold(".git"));
        assert_eq!(free_name(&taken, ".git").as_deref(), Some(".git (2)"));
        // Every try taken: no name.
        for n in 2..=MAX_NAME_TRIES {
            taken.insert(fold(&format!("full ({n})")));
        }
        taken.insert(fold("full"));
        assert_eq!(free_name(&taken, "full"), None);
    }

    #[test]
    fn storage_access_mapping() {
        assert_eq!(StorageAccess::from_raw(Some(0)), StorageAccess::ReadWrite);
        assert_eq!(StorageAccess::from_raw(Some(1)), StorageAccess::ReadOnly);
        assert_eq!(
            StorageAccess::from_raw(Some(2)),
            StorageAccess::ReadOnlyWithDeletion
        );
        assert_eq!(StorageAccess::from_raw(None), StorageAccess::Unknown);
        assert_eq!(StorageAccess::from_raw(Some(77)), StorageAccess::Unknown);
        assert_eq!(
            StorageAccess::from_raw(Some(u32::MAX)),
            StorageAccess::Unknown
        );
        assert!(StorageAccess::ReadWrite.writable() && StorageAccess::ReadWrite.can_delete());
        assert!(StorageAccess::Unknown.writable() && StorageAccess::Unknown.can_delete());
        assert!(!StorageAccess::ReadOnly.writable() && !StorageAccess::ReadOnly.can_delete());
        assert!(
            !StorageAccess::ReadOnlyWithDeletion.writable()
                && StorageAccess::ReadOnlyWithDeletion.can_delete()
        );
    }

    #[test]
    fn host_walk_is_planned_and_bounded() {
        let root = std::env::temp_dir().join(format!("atlas-wpd-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tree = root.join("top");
        std::fs::create_dir_all(tree.join("b").join("deep")).unwrap();
        std::fs::write(tree.join("b.txt"), b"12345").unwrap();
        std::fs::write(tree.join("a.txt"), b"123").unwrap();
        std::fs::write(tree.join("b").join("c.bin"), b"1234567").unwrap();
        // A link, when this process may make one without elevation.
        let linked =
            std::os::windows::fs::symlink_file(tree.join("a.txt"), tree.join("link.txt")).is_ok();
        let loose = root.join("loose.txt");
        std::fs::write(&loose, b"ab").unwrap();
        let limits = PlanLimits {
            max_children: 100,
            max_total: 100,
            max_depth: 8,
        };
        let plan = plan_sources(&[tree.clone(), loose.clone()], limits).unwrap();
        let names: Vec<&str> = plan.items.iter().map(|i| i.name.as_str()).collect();
        // Folders come before their contents; siblings are sorted.
        assert_eq!(names[0], "top");
        let pos = |n: &str| names.iter().position(|x| *x == n).unwrap();
        assert!(pos("top") < pos("a.txt") && pos("a.txt") < pos("b") && pos("b") < pos("c.bin"));
        assert!(pos("b") < pos("deep"));
        assert_eq!(plan.files, 4);
        assert_eq!(plan.folders, 3);
        assert_eq!(plan.bytes, 3 + 5 + 7 + 2);
        assert_eq!(plan.skipped_links, u64::from(linked));
        assert!(plan.items[pos("c.bin")].parent == Some(pos("b")));
        // Caps are errors, checked before anything is written.
        let few = PlanLimits {
            max_total: 3,
            ..limits
        };
        assert!(plan_sources(std::slice::from_ref(&tree), few).is_err());
        let narrow = PlanLimits {
            max_children: 2,
            ..limits
        };
        assert!(plan_sources(std::slice::from_ref(&tree), narrow).is_err());
        let shallow = PlanLimits {
            max_depth: 0,
            ..limits
        };
        assert!(plan_sources(std::slice::from_ref(&tree), shallow).is_err());
        // A missing source is an error, not a skip.
        assert!(plan_sources(&[root.join("missing")], limits).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn removed_nodes_are_not_found_and_caches_forget_them() {
        let mut nodes = Interner::new(rec("root"), 10);
        let a = nodes.intern(rec("a")).unwrap();
        nodes.remove(a);
        assert!(nodes.get(a).is_none());
        let again = nodes.intern(rec("a")).unwrap();
        assert_ne!(a, again);
        assert!(nodes.get(again).is_some());
        let mut cache = FolderCache::default();
        cache.put(NodeId(1), &[("x".to_owned(), NodeId(7))]);
        cache.put(NodeId(2), &[("y".to_owned(), NodeId(8))]);
        cache.forget_nodes(&[NodeId(7)]);
        assert!(cache.get(NodeId(1)).is_none() && cache.get(NodeId(2)).is_some());
        assert_eq!(cache.order.len(), 1);
        cache.remove(NodeId(2));
        assert!(cache.get(NodeId(2)).is_none() && cache.order.is_empty());
    }

    #[test]
    #[allow(clippy::print_stdout)] // Shows what this machine has.
    fn listing_devices_does_not_fail_here() {
        let devices = list_devices(&[]).expect("listing works with or without devices");
        println!("portable devices: {devices:#?}");
    }
}
