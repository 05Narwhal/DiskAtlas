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

//! iPhone and iPad over USB (x2 §3.7), through usbmuxd and the `idevice` crate.
//!
//! `list_devices` asks usbmuxd for the devices and lockdown for their names, pairing state and
//! storage. [`open_media`] opens the media partition (DCIM, Downloads, Books, Recordings) over AFC
//! as an [`IosFs`]. [`open_apps`] opens a virtual folder with one subfolder per app that has File
//! Sharing on; entering an app opens its Documents folder through house_arrest. The discovery code
//! began as `photos-import/src/iphone.rs` in Lumen (same author, GPL-3.0-or-later).
//!
//! Writes (x2 §3.7, last bullet) are the same set as `wpd.rs`: [`IosFs::create_folder`],
//! [`IosFs::copy_in`] and [`IosFs::delete`], only on the user's explicit action. AFC has no
//! `O_EXCL` and its write modes truncate, so every write first asks the device whether the path
//! exists and never opens an existing file for writing.
//!
//! # Threading
//!
//! `idevice` is async; the engine is not. Every opened [`IosFs`] owns ONE worker thread with its
//! own current-thread tokio runtime and every AFC client. [`IosFs`] sends requests over a channel
//! and waits for the reply, at most [`REQUEST_TIMEOUT`] without a sign of life (a transfer reports
//! progress per chunk). A timeout, a disconnect or a socket error marks the filesystem dead: every
//! later call fails at once. When the last handle drops, the channel closes and the worker ends;
//! it is never joined, so a device that hangs inside a call cannot block the thread that dropped
//! the handle. tokio lives only here, never in GPUI code.
//!
//! # Hostile input
//!
//! Everything a device says is hostile: names go through `names::sanitize` and are made unique per
//! folder (the raw device path is kept per node for AFC calls), names that would leave their folder
//! are dropped, folders stop at [`MAX_CHILDREN`], the node table at [`MAX_NODES`], depth at
//! [`MAX_DEPTH`], raw paths at [`MAX_RAW_PATH`] bytes, sizes and times are parsed with checks, and a
//! transfer is cut off at the declared size plus a margin.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::future::Future;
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
use idevice::afc::AfcClient;
use idevice::afc::opcode::AfcFopenMode;
use idevice::house_arrest::HouseArrestClient;
use idevice::installation_proxy::InstallationProxyClient;
use idevice::lockdown::LockdownClient;
use idevice::provider::{IdeviceProvider, UsbmuxdProvider};
use idevice::usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection, UsbmuxdDevice};
use idevice::{IdeviceError, IdeviceService};

use super::upload::{
    CopyInProgress, CopyInReport, MAX_NAME_TRIES, Plan, PlanLimits, check_device_name, fold,
    free_name, plan_sources,
};

/// Label sent to lockdown; shows up in the device's pairing records.
const LABEL: &str = "Disk Atlas";

/// Longest wait to reach usbmuxd, and for the pair record.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Longest wait for one lockdown step while listing devices.
const STEP_TIMEOUT: Duration = Duration::from_secs(5);

/// Longest wait for the whole of [`list_devices`] or [`list_file_sharing_apps`].
const LIST_TIMEOUT: Duration = Duration::from_secs(20);

/// Longest wait for a device to answer (or, in a transfer, to deliver the next chunk).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Devices read from usbmuxd.
pub const MAX_DEVICES: usize = 64;

/// File Sharing apps kept from the installed list.
pub const MAX_APPS: usize = 1000;

/// Children listed per folder. Past this the listing ends with an error (the entries already
/// delivered stay valid), which the app shows as a folder too large to list.
pub const MAX_CHILDREN: usize = 100_000;

/// Nodes remembered per opened filesystem.
pub const MAX_NODES: usize = 500_000;

/// Folders whose finished listing is kept for `lookup`.
const MAX_CACHED_FOLDERS: usize = 64;

/// Open listings the worker keeps at once.
const MAX_OPEN_LISTINGS: usize = 32;

/// Entries asked of the device per call (one `get_file_info` each).
const CHUNK: usize = 64;

/// Deepest folder tree a node may sit in.
pub const MAX_DEPTH: usize = 256;

/// Longest raw device path, in bytes.
pub const MAX_RAW_PATH: usize = 4096;

/// Longest single raw name, in bytes.
const MAX_RAW_NAME: usize = 1024;

/// House_arrest connections kept open at once (the least recently used is closed).
const MAX_OPEN_APPS: usize = 16;

/// Bytes asked of AFC per read.
const READ_CHUNK: usize = 1 << 20;

/// Longest wait for one delete (a folder is one `remove_all` call).
const DELETE_TIMEOUT: Duration = Duration::from_secs(300);

/// What the caller waits for a delete: a little longer than the worker does, so the worker's own
/// timeout is the one that fires.
const DELETE_WAIT: Duration = Duration::from_secs(310);

/// Bytes sent to AFC per write.
const WRITE_CHUNK: usize = 1 << 20;

/// A transfer may run past the declared size by this much before it is cut off.
const SIZE_MARGIN: u64 = 1 << 20;

/// Longest bundle id or app name taken from the app list, in bytes.
const MAX_APP_STRING: usize = 255;

/// File name prefix of the spooled copies in the cache folder.
pub(crate) const SPOOL_PREFIX: &str = "atlas-ios-";

// ---------------------------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------------------------

/// Where a device stands, as far as the row can say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IosState {
    /// Paired and answering.
    Ready,
    /// The phone is asking (or has not yet been asked) "Trust this computer?": waiting.
    TrustRequired,
    /// Paired, but locked or not answering until it is unlocked.
    Locked,
    /// No pair record on this computer, or the user said no.
    NotPaired,
}

/// A connected iPhone or iPad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IosDevice {
    /// The device's unique id, to pass to the `open_*` functions.
    pub udid: String,
    /// The name the user gave it (or the model, or "iPhone").
    pub name: String,
    /// `ProductType`, like "iPhone15,2".
    pub model: Option<String>,
    /// Pairing and lock state.
    pub state: IosState,
    /// Capacity as the phone was sold, if known.
    pub capacity: Option<u64>,
    /// Free bytes, if known.
    pub free: Option<u64>,
}

/// Why the device list could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IosError {
    /// usbmuxd is not reachable: Apple Mobile Device Service (Windows) or usbmuxd (Linux) is not
    /// installed or not running. Never confused with "no device plugged in".
    ServiceMissing,
    /// Anything else, in words for the user.
    Device(String),
}

impl std::fmt::Display for IosError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ServiceMissing => write!(f, "usbmuxd is not available. {}", service_hint()),
            Self::Device(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for IosError {}

/// What to install when usbmuxd is missing.
pub fn service_hint() -> &'static str {
    if cfg!(windows) {
        "Install Apple Devices from the Microsoft Store, or iTunes."
    } else if cfg!(target_os = "macos") {
        "usbmuxd is built into macOS: reconnect the device."
    } else {
        "Install usbmuxd."
    }
}

/// What lockdown told about a device earlier: not asked again while the device stays listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IosKnown {
    pub name: String,
    pub model: Option<String>,
    pub capacity: Option<u64>,
    pub free: Option<u64>,
}

/// Devices already probed, by udid. Only devices that were `Ready` go in; their name and storage
/// figures stay as they were until the device is unplugged (the caller drops the entry then).
pub type IosNames = HashMap<String, IosKnown>;

/// Runs `fut` for at most `limit`; a timeout is `IdeviceError::Timeout`.
async fn limited<T>(
    limit: Duration,
    fut: impl Future<Output = std::result::Result<T, IdeviceError>>,
) -> std::result::Result<T, IdeviceError> {
    match tokio::time::timeout(limit, fut).await {
        Ok(result) => result,
        Err(_) => Err(IdeviceError::Timeout),
    }
}

fn runtime() -> std::result::Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("could not start the device runtime: {e}"))
}

/// The state a failed lockdown step stands for. A missing pair record is `Usbmuxd(_)`.
fn state_from_error(e: &IdeviceError) -> IosState {
    match e {
        IdeviceError::InvalidHostID | IdeviceError::PairingDialogResponsePending => {
            IosState::TrustRequired
        }
        IdeviceError::UserDeniedPairing | IdeviceError::Usbmuxd(_) => IosState::NotPaired,
        // DeviceLocked, PasswordProtected and everything else: not answering until unlocked.
        _ => IosState::Locked,
    }
}

/// Words for an error the user can act on.
fn describe(e: &IdeviceError) -> String {
    match e {
        IdeviceError::InvalidHostID | IdeviceError::PairingDialogResponsePending => {
            "Unlock the device and tap Trust.".into()
        }
        IdeviceError::UserDeniedPairing => "The device does not trust this computer.".into(),
        IdeviceError::DeviceNotFound | IdeviceError::NoEstablishedConnection => {
            "The device disconnected.".into()
        }
        IdeviceError::DeviceLocked | IdeviceError::PasswordProtected => {
            "Unlock the device and try again.".into()
        }
        IdeviceError::Timeout => "The device did not answer in time.".into(),
        other => other.to_string(),
    }
}

/// usbmuxd lists a device once per connection (USB, Wi-Fi sync) under one UDID. Keep one entry per
/// UDID, in first-seen order, preferring the USB connection.
fn unique_phones(devices: Vec<UsbmuxdDevice>) -> Vec<UsbmuxdDevice> {
    let mut out: Vec<UsbmuxdDevice> = Vec::with_capacity(devices.len().min(MAX_DEVICES));
    for d in devices {
        match out.iter().position(|o| o.udid == d.udid) {
            Some(i) => {
                if matches!(d.connection_type, Connection::Usb)
                    && !matches!(out[i].connection_type, Connection::Usb)
                {
                    out[i] = d;
                }
            }
            None => {
                if out.len() < MAX_DEVICES {
                    out.push(d);
                }
            }
        }
    }
    out
}

/// `(capacity, free)` from a `com.apple.disk_usage` reply. `AmountDataAvailable` is what is free
/// now; `TotalDataAvailable` adds what iOS could purge (it read ~70 GB where Settings said 2 GB),
/// so it is only a fallback.
fn storage_from_disk_usage(usage: &plist::Dictionary) -> Option<(u64, u64)> {
    let get = |k: &str| usage.get(k).and_then(plist::Value::as_unsigned_integer);
    let capacity = get("TotalDiskCapacity")?;
    let free = get("AmountDataAvailable").or_else(|| get("TotalDataAvailable"))?;
    Some((capacity, free.min(capacity)))
}

/// `(capacity, free)` from AFC's device info, which describes only the data filesystem.
fn storage_from_afc_info(kvs: &HashMap<String, String>) -> Option<(u64, u64)> {
    let get = |k: &str| kvs.get(k).and_then(|v| v.trim().parse::<u64>().ok());
    let capacity = get("FSTotalBytes")?;
    let free = get("FSFreeBytes")?;
    Some((capacity, free.min(capacity)))
}

/// Everything one probe learned.
struct Probe {
    state: IosState,
    name: Option<String>,
    model: Option<String>,
    storage: Option<(u64, u64)>,
}

impl Probe {
    fn without_session(state: IosState) -> Self {
        Self {
            state,
            name: None,
            model: None,
            storage: None,
        }
    }
}

/// A string value of lockdown, bounded.
fn bounded_string(value: &plist::Value) -> Option<String> {
    value
        .as_string()
        .map(|s| s.trim().chars().take(MAX_APP_STRING).collect::<String>())
        .filter(|s| !s.is_empty())
}

/// Asks the device: name and model (readable before pairing), then, with a session, the storage.
async fn probe(mux: &mut UsbmuxdConnection, d: &UsbmuxdDevice) -> Probe {
    let provider = d.to_provider(UsbmuxdAddr::default(), LABEL);
    let mut lockdown = match limited(STEP_TIMEOUT, LockdownClient::connect(&provider)).await {
        Ok(lockdown) => lockdown,
        Err(e) => return Probe::without_session(state_from_error(&e)),
    };
    let name = limited(STEP_TIMEOUT, lockdown.get_value(Some("DeviceName"), None))
        .await
        .ok()
        .and_then(|v| bounded_string(&v));
    let model = limited(STEP_TIMEOUT, lockdown.get_value(Some("ProductType"), None))
        .await
        .ok()
        .and_then(|v| bounded_string(&v));
    let pair = match limited(CONNECT_TIMEOUT, mux.get_pair_record(&d.udid)).await {
        Ok(pair) => pair,
        Err(e) => {
            return Probe {
                state: state_from_error(&e),
                name,
                model,
                storage: None,
            };
        }
    };
    if let Err(e) = limited(STEP_TIMEOUT, lockdown.start_session(&pair)).await {
        return Probe {
            state: state_from_error(&e),
            name,
            model,
            storage: None,
        };
    }
    let storage = limited(
        STEP_TIMEOUT,
        lockdown.get_value(None, Some("com.apple.disk_usage")),
    )
    .await
    .ok()
    .and_then(|v| v.as_dictionary().and_then(storage_from_disk_usage));
    Probe {
        state: IosState::Ready,
        name,
        model,
        storage,
    }
}

fn device_from(d: &UsbmuxdDevice, name: Option<String>, model: Option<String>) -> IosDevice {
    IosDevice {
        name: name.unwrap_or_else(|| model.clone().unwrap_or_else(|| "iPhone".into())),
        model,
        udid: d.udid.clone(),
        state: IosState::Ready,
        capacity: None,
        free: None,
    }
}

async fn list_devices_async(named: &mut IosNames) -> std::result::Result<Vec<IosDevice>, IosError> {
    let mut mux = limited(CONNECT_TIMEOUT, UsbmuxdConnection::default())
        .await
        .map_err(|_| IosError::ServiceMissing)?;
    let devices = limited(CONNECT_TIMEOUT, mux.get_devices())
        .await
        .map_err(|e| IosError::Device(describe(&e)))?;
    let devices = unique_phones(devices);
    let mut out = Vec::with_capacity(devices.len());
    for d in &devices {
        if let Some(known) = named.get(&d.udid) {
            out.push(IosDevice {
                udid: d.udid.clone(),
                name: known.name.clone(),
                model: known.model.clone(),
                state: IosState::Ready,
                capacity: known.capacity,
                free: known.free,
            });
            continue;
        }
        let probed = probe(&mut mux, d).await;
        let mut device = device_from(d, probed.name, probed.model);
        device.state = probed.state;
        if let Some((capacity, free)) = probed.storage {
            device.capacity = Some(capacity);
            device.free = Some(free);
        }
        if device.state == IosState::Ready {
            named.insert(
                d.udid.clone(),
                IosKnown {
                    name: device.name.clone(),
                    model: device.model.clone(),
                    capacity: device.capacity,
                    free: device.free,
                },
            );
        }
        out.push(device);
    }
    // Forget devices that went away, so a replugged phone is asked again.
    named.retain(|udid, _| devices.iter().any(|d| &d.udid == udid));
    Ok(out)
}

/// Every device usbmuxd knows about, with its name, state and storage. Blocking, on its own
/// current-thread runtime: call it from a plain thread. An unreachable usbmuxd is
/// [`IosError::ServiceMissing`], never an empty list. At most [`MAX_DEVICES`] devices.
///
/// `named` caches what was learned about `Ready` devices: they are not asked again while they
/// stay listed. A device that could not be probed (locked, not yet trusted) is asked next time.
pub fn list_devices(named: &mut IosNames) -> std::result::Result<Vec<IosDevice>, IosError> {
    let rt = runtime().map_err(IosError::Device)?;
    rt.block_on(async {
        match tokio::time::timeout(LIST_TIMEOUT, list_devices_async(named)).await {
            Ok(result) => result,
            Err(_) => Err(IosError::Device(
                "The device list did not answer in time.".into(),
            )),
        }
    })
}

// ---------------------------------------------------------------------------------------------
// File Sharing apps
// ---------------------------------------------------------------------------------------------

/// An app whose Documents folder is open to File Sharing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IosApp {
    pub bundle_id: String,
    pub name: String,
}

/// The apps with `UIFileSharingEnabled` true out of an installation_proxy lookup, named by display
/// name, then bundle name, then bundle id; sorted by name and capped at [`MAX_APPS`]. Entries that
/// are not dictionaries and bundle ids that are empty or too long are skipped.
fn file_sharing_apps(apps: HashMap<String, plist::Value>) -> Vec<IosApp> {
    let mut out: Vec<IosApp> = apps
        .into_iter()
        .filter_map(|(bundle_id, info)| {
            if bundle_id.is_empty() || bundle_id.len() > MAX_APP_STRING {
                return None;
            }
            let info = info.as_dictionary()?;
            if info.get("UIFileSharingEnabled")?.as_boolean() != Some(true) {
                return None;
            }
            let text = |key: &str| {
                info.get(key)
                    .and_then(plist::Value::as_string)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.len() <= MAX_APP_STRING)
                    .map(str::to_owned)
            };
            let name = text("CFBundleDisplayName")
                .or_else(|| text("CFBundleName"))
                .unwrap_or_else(|| bundle_id.clone());
            Some(IosApp { bundle_id, name })
        })
        .collect();
    out.sort_by_cached_key(|app| (fold(&app.name), app.bundle_id.clone()));
    out.truncate(MAX_APPS);
    out
}

async fn apps_for(
    provider: &dyn IdeviceProvider,
) -> std::result::Result<Vec<IosApp>, IdeviceError> {
    let mut proxy = limited(REQUEST_TIMEOUT, InstallationProxyClient::connect(provider)).await?;
    let apps = limited(REQUEST_TIMEOUT, proxy.get_apps(Some("User"), None)).await?;
    Ok(file_sharing_apps(apps))
}

/// The apps of device `udid` that have File Sharing on, sorted by name, at most [`MAX_APPS`].
/// Blocking: call it from a plain thread.
#[allow(dead_code)] // `open_apps` lists them inside its worker; kept for Properties and tests.
pub fn list_file_sharing_apps(udid: &str) -> std::result::Result<Vec<IosApp>, IosError> {
    let rt = runtime().map_err(IosError::Device)?;
    rt.block_on(async {
        let work = async {
            let mut mux = limited(CONNECT_TIMEOUT, UsbmuxdConnection::default())
                .await
                .map_err(|_| IosError::ServiceMissing)?;
            let device = limited(CONNECT_TIMEOUT, mux.get_device(udid))
                .await
                .map_err(|e| IosError::Device(describe(&e)))?;
            let provider = device.to_provider(UsbmuxdAddr::default(), LABEL);
            apps_for(&provider)
                .await
                .map_err(|e| IosError::Device(describe(&e)))
        };
        match tokio::time::timeout(LIST_TIMEOUT, work).await {
            Ok(result) => result,
            Err(_) => Err(IosError::Device(
                "The device did not answer in time.".into(),
            )),
        }
    })
}

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fail {
    NotConnected,
    Denied,
    NotFound,
    Exists,
    TimedOut,
    TooLarge,
    Other,
}

/// An error from the worker, in a form that crosses threads.
#[derive(Debug, Clone)]
struct IosFail {
    fail: Fail,
    detail: String,
}

impl IosFail {
    fn new(fail: Fail, detail: impl Into<String>) -> Self {
        Self {
            fail,
            detail: detail.into(),
        }
    }

    fn from_idevice(e: &IdeviceError) -> Self {
        use idevice::afc::errors::AfcError;
        let fail = match e {
            IdeviceError::Afc(AfcError::PermDenied) => Fail::Denied,
            IdeviceError::Afc(AfcError::ObjectNotFound) | IdeviceError::NotFound => Fail::NotFound,
            IdeviceError::Afc(AfcError::ServiceNotConnected | AfcError::MuxError) => {
                Fail::NotConnected
            }
            IdeviceError::Afc(_) => Fail::Other,
            IdeviceError::InvalidHostID
            | IdeviceError::PairingDialogResponsePending
            | IdeviceError::UserDeniedPairing
            | IdeviceError::DeviceLocked
            | IdeviceError::PasswordProtected => Fail::Denied,
            IdeviceError::Timeout => Fail::TimedOut,
            IdeviceError::Socket(_)
            | IdeviceError::NoEstablishedConnection
            | IdeviceError::DeviceNotFound
            | IdeviceError::Usbmuxd(_) => Fail::NotConnected,
            _ => Fail::Other,
        };
        Self::new(fail, describe(e))
    }

    /// True when the connection to the device is gone, so every later call would fail too.
    fn is_fatal(&self) -> bool {
        matches!(self.fail, Fail::NotConnected | Fail::TimedOut)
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
            Fail::Denied => Error::AccessDenied { context },
            Fail::TooLarge => Corruption::new(
                "iOS device",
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
                    Fail::Exists => io::ErrorKind::AlreadyExists,
                    Fail::TimedOut => io::ErrorKind::TimedOut,
                    _ => io::ErrorKind::Other,
                };
                Error::io(context, io::Error::new(kind, self.detail))
            }
        }
    }
}

type WResult<T> = std::result::Result<T, IosFail>;

fn idev<T>(r: std::result::Result<T, IdeviceError>) -> WResult<T> {
    r.map_err(|e| IosFail::from_idevice(&e))
}

fn limit_error(what: &'static str, limit: u64) -> Error {
    Corruption::new(
        "iOS device",
        Location::Unspecified,
        CorruptKind::LimitExceeded { what, limit },
    )
    .into()
}

// ---------------------------------------------------------------------------------------------
// Pure helpers (tested without a device)
// ---------------------------------------------------------------------------------------------

/// The name an entry is shown under: sanitized for a Windows host and unique in its folder. An
/// empty name becomes "Unnamed".
fn display_name(raw: Option<&str>, taken: &mut NameSet) -> String {
    let raw = match raw.map(str::trim) {
        Some(name) if !name.is_empty() => name,
        _ => "Unnamed",
    };
    let clean = sanitize(raw, HostRules::Windows);
    taken.unique(&clean, HostRules::Windows)
}

/// True for a raw name that may be joined to its folder's path: not empty, not `.` or `..`, no
/// slash or NUL, not absurdly long.
fn valid_raw_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.len() <= MAX_RAW_NAME
        && !name.contains(['/', '\0'])
}

/// `dir` + `/` + `name`, or `None` when the child would sit deeper than [`MAX_DEPTH`] (given the
/// parent's depth) or its path would pass [`MAX_RAW_PATH`] bytes.
fn child_path(dir: &str, parent_depth: usize, name: &str) -> Option<String> {
    if parent_depth >= MAX_DEPTH || !valid_raw_name(name) {
        return None;
    }
    let path = format!("{}/{}", dir.trim_end_matches('/'), name);
    (path.len() <= MAX_RAW_PATH).then_some(path)
}

/// What AFC said about one entry, made safe.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RawInfo {
    kind: NodeKind,
    size: Option<u64>,
    modified: Option<Timestamp>,
    link_target: Option<String>,
}

impl RawInfo {
    /// An entry the device would not describe.
    fn unknown() -> Self {
        Self {
            kind: NodeKind::Other,
            size: None,
            modified: None,
            link_target: None,
        }
    }
}

/// Reads the key/value strings of `GetFileInfo`. Nothing in them is trusted: a size that is
/// missing, negative or past `i64::MAX` is `None`, so is a time at or before the epoch, and a
/// link target is bounded. Times are nanoseconds since the Unix epoch in UTC.
fn parse_info(kvs: &HashMap<String, String>) -> RawInfo {
    let kind = match kvs.get("st_ifmt").map(String::as_str) {
        Some("S_IFDIR") => NodeKind::Directory,
        Some("S_IFREG") => NodeKind::File,
        Some("S_IFLNK") => NodeKind::Symlink,
        _ => NodeKind::Other,
    };
    let size = if kind == NodeKind::Directory {
        None
    } else {
        kvs.get("st_size")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&v| v <= i64::MAX as u64)
    };
    let modified = kvs
        .get("st_mtime")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|&nanos| nanos > 0)
        .map(Timestamp::from_unix_nanos);
    let link_target = if kind == NodeKind::Symlink {
        kvs.get("st_link_target")
            .filter(|t| !t.is_empty() && t.len() <= MAX_RAW_PATH)
            .cloned()
    } else {
        None
    };
    RawInfo {
        kind,
        size,
        modified,
        link_target,
    }
}

// ---------------------------------------------------------------------------------------------
// Nodes
// ---------------------------------------------------------------------------------------------

/// What is known about one node.
#[derive(Debug, Clone)]
struct NodeRec {
    /// Identity: the app and the raw path (the apps' virtual root has its own).
    key: String,
    /// The bundle id whose house_arrest connection serves this node; `None` on the media partition
    /// and for the virtual root.
    app: Option<String>,
    /// The raw device path, sent back to AFC as it came.
    path: String,
    depth: usize,
    kind: NodeKind,
    size: Option<u64>,
    modified: Option<Timestamp>,
    link_target: Option<String>,
}

fn node_key(app: Option<&str>, path: &str) -> String {
    match app {
        Some(app) => format!("{app}\0{path}"),
        None => path.to_owned(),
    }
}

/// Nodes by consecutive [`NodeId`]s from 1. Bounded: it never grows past `cap`, and a key is
/// interned once however often its folder is listed.
struct Interner {
    /// `None` for a node whose path was deleted (the slot stays used).
    recs: Vec<Option<NodeRec>>,
    by_key: HashMap<String, usize>,
    cap: usize,
}

impl Interner {
    fn new(root: NodeRec, cap: usize) -> Self {
        let mut by_key = HashMap::new();
        by_key.insert(root.key.clone(), 0);
        Self {
            recs: vec![Some(root)],
            by_key,
            cap: cap.max(1),
        }
    }

    /// The node for `rec.key`, updated to `rec`; `None` when the table is full.
    fn intern(&mut self, rec: NodeRec) -> Option<NodeId> {
        if let Some(&index) = self.by_key.get(&rec.key) {
            let slot = self.recs.get_mut(index)?;
            *slot = Some(rec);
            return Some(NodeId(index as u64 + 1));
        }
        if self.recs.len() >= self.cap {
            return None;
        }
        let index = self.recs.len();
        self.by_key.insert(rec.key.clone(), index);
        self.recs.push(Some(rec));
        Some(NodeId(index as u64 + 1))
    }

    fn get(&self, node: NodeId) -> Option<&NodeRec> {
        let index = usize::try_from(node.0.checked_sub(1)?).ok()?;
        self.recs.get(index)?.as_ref()
    }

    /// Forgets `node` and everything below it (its path was deleted from the device). The slots
    /// stay used; a later `intern` of the same path makes a new node. Returns the forgotten nodes.
    fn remove_tree(&mut self, node: NodeId) -> Vec<NodeId> {
        let Some(rec) = self.get(node) else {
            return Vec::new();
        };
        let own = rec.key.clone();
        let prefix = node_key(
            rec.app.as_deref(),
            &format!("{}/", rec.path.trim_end_matches('/')),
        );
        let doomed: Vec<(String, usize)> = self
            .by_key
            .iter()
            .filter(|(key, _)| **key == own || key.starts_with(&prefix))
            .map(|(key, &index)| (key.clone(), index))
            .collect();
        let mut out = Vec::with_capacity(doomed.len());
        for (key, index) in doomed {
            self.by_key.remove(&key);
            if let Some(slot) = self.recs.get_mut(index) {
                *slot = None;
            }
            out.push(NodeId(index as u64 + 1));
        }
        out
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
// The worker
// ---------------------------------------------------------------------------------------------

/// What the filesystem shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// The media partition over AFC.
    Media,
    /// The photos folder (`/DCIM`) of the media partition, as a volume of its own.
    Photos,
    /// A folder per File Sharing app, each over house_arrest.
    Apps,
}

/// One entry of a listing, as the worker read it.
struct RawEntry {
    name: String,
    info: RawInfo,
}

enum Cmd {
    ListOpen {
        app: Option<String>,
        path: String,
    },
    ListNext {
        handle: u64,
        max: usize,
    },
    ListClose {
        handle: u64,
    },
    Fetch {
        app: Option<String>,
        path: String,
        file: File,
        limit: u64,
        expected: Option<u64>,
    },
    /// Makes a folder; the path must not exist.
    MakeDir {
        app: Option<String>,
        path: String,
    },
    /// Sends a host file to a path that must not exist.
    Put {
        app: Option<String>,
        path: String,
        src: PathBuf,
        size: u64,
        /// Modification time in nanoseconds since the epoch, set after the copy.
        mtime: Option<u64>,
        cancel: Arc<AtomicBool>,
    },
    /// Removes a file, or a folder with what is in it.
    Delete {
        app: Option<String>,
        path: String,
        is_dir: bool,
    },
}

enum Reply {
    Handle(u64),
    Entries {
        items: Vec<RawEntry>,
        done: bool,
    },
    Fetched(u64),
    /// Bytes moved since the last message: a sign of life, and what a caller's progress counts.
    Progress(u64),
    Done,
    Cancelled,
    Failed(IosFail),
}

struct Msg {
    cmd: Cmd,
    reply: Option<Sender<Reply>>,
}

struct Opened {
    capacity: Option<u64>,
    free: Option<u64>,
    apps: Vec<IosApp>,
}

struct Listing {
    app: Option<String>,
    dir: String,
    names: VecDeque<String>,
}

struct Worker {
    provider: UsbmuxdProvider,
    mode: Mode,
    media: Option<AfcClient>,
    /// Open house_arrest connections, the least recently used first.
    apps: Vec<(String, AfcClient)>,
    listings: HashMap<u64, Listing>,
    next_handle: u64,
}

/// The lockdown session of a device, for the storage figures.
async fn lockdown_storage(mux: &mut UsbmuxdConnection, d: &UsbmuxdDevice) -> Option<(u64, u64)> {
    let pair = limited(CONNECT_TIMEOUT, mux.get_pair_record(&d.udid))
        .await
        .ok()?;
    let provider = d.to_provider(UsbmuxdAddr::default(), LABEL);
    let mut lockdown = limited(STEP_TIMEOUT, LockdownClient::connect(&provider))
        .await
        .ok()?;
    limited(STEP_TIMEOUT, lockdown.start_session(&pair))
        .await
        .ok()?;
    let usage = limited(
        STEP_TIMEOUT,
        lockdown.get_value(None, Some("com.apple.disk_usage")),
    )
    .await
    .ok()?;
    usage.as_dictionary().and_then(storage_from_disk_usage)
}

/// True when `path` exists on the device. A missing path is `false`; any other failure is an error.
async fn afc_exists(client: &mut AfcClient, path: &str) -> WResult<bool> {
    match limited(REQUEST_TIMEOUT, client.get_file_info_raw(path.to_owned())).await {
        Ok(_) => Ok(true),
        Err(e) => {
            let fail = IosFail::from_idevice(&e);
            if fail.fail == Fail::NotFound {
                Ok(false)
            } else {
                Err(fail)
            }
        }
    }
}

fn exists_error() -> IosFail {
    IosFail::new(Fail::Exists, "the name is already in use")
}

/// Reads until `buf` is full or the file ends; the count read. Bounded by `buf.len()`.
fn fill(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0usize;
    while n < buf.len() {
        match file.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n = n.saturating_add(k).min(buf.len()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

impl Worker {
    async fn start(udid: &str, mode: Mode) -> WResult<(Self, Opened)> {
        let mut mux = limited(CONNECT_TIMEOUT, UsbmuxdConnection::default())
            .await
            .map_err(|_| IosFail::new(Fail::NotConnected, IosError::ServiceMissing.to_string()))?;
        let device = idev(limited(CONNECT_TIMEOUT, mux.get_device(udid)).await)?;
        let provider = device.to_provider(UsbmuxdAddr::default(), LABEL);
        let mut worker = Worker {
            provider,
            mode,
            media: None,
            apps: Vec::new(),
            listings: HashMap::new(),
            next_handle: 1,
        };
        let mut opened = Opened {
            capacity: None,
            free: None,
            apps: Vec::new(),
        };
        match mode {
            Mode::Media | Mode::Photos => {
                let mut afc =
                    idev(limited(REQUEST_TIMEOUT, AfcClient::connect(&worker.provider)).await)?;
                // A locked or untrusting phone connects to AFC and then shows no DCIM; say what to
                // do instead of opening an empty folder.
                if mode == Mode::Photos && !afc_exists(&mut afc, PHOTOS_ROOT).await? {
                    return Err(IosFail::new(Fail::NotFound, PHOTOS_MISSING));
                }
                let storage = match lockdown_storage(&mut mux, &device).await {
                    Some(storage) => Some(storage),
                    None => limited(REQUEST_TIMEOUT, afc.get_device_info_raw())
                        .await
                        .ok()
                        .and_then(|kvs| storage_from_afc_info(&kvs)),
                };
                if let Some((capacity, free)) = storage {
                    opened.capacity = Some(capacity);
                    opened.free = Some(free);
                }
                worker.media = Some(afc);
            }
            Mode::Apps => {
                opened.apps = idev(apps_for(&worker.provider).await)?;
                if let Some((capacity, free)) = lockdown_storage(&mut mux, &device).await {
                    opened.capacity = Some(capacity);
                    opened.free = Some(free);
                }
            }
        }
        Ok((worker, opened))
    }

    /// The AFC connection that serves `app` (the media partition for `None`), opened on first use.
    async fn client(&mut self, app: Option<&str>) -> WResult<&mut AfcClient> {
        let Some(bundle) = app else {
            return self
                .media
                .as_mut()
                .ok_or_else(|| IosFail::new(Fail::NotFound, "this folder is not on the device"));
        };
        if self.mode != Mode::Apps {
            return Err(IosFail::new(
                Fail::NotFound,
                "this folder is not on the device",
            ));
        }
        if let Some(at) = self.apps.iter().position(|(id, _)| id == bundle) {
            let used = self.apps.remove(at);
            self.apps.push(used);
        } else {
            let house =
                idev(limited(REQUEST_TIMEOUT, HouseArrestClient::connect(&self.provider)).await)?;
            let afc = idev(limited(REQUEST_TIMEOUT, house.vend_documents(bundle)).await)?;
            if self.apps.len() >= MAX_OPEN_APPS {
                // Dropping the client closes its socket.
                self.apps.remove(0);
            }
            self.apps.push((bundle.to_owned(), afc));
        }
        self.apps
            .last_mut()
            .map(|(_, afc)| afc)
            .ok_or_else(|| IosFail::new(Fail::Other, "no connection"))
    }

    async fn handle(&mut self, cmd: Cmd, send: &dyn Fn(Reply) -> bool) -> WResult<Reply> {
        match cmd {
            Cmd::ListOpen { app, path } => {
                if self.listings.len() >= MAX_OPEN_LISTINGS {
                    return Err(IosFail::new(Fail::Other, "too many folders open at once"));
                }
                let client = self.client(app.as_deref()).await?;
                let names = idev(limited(REQUEST_TIMEOUT, client.list_dir(path.clone())).await)?;
                // Bounded and clean: no `.`/`..`, nothing that leaves the folder, no repeats, and
                // one past the cap so the caller can tell the folder is too large.
                let mut seen = HashSet::new();
                let names: VecDeque<String> = names
                    .into_iter()
                    .filter(|n| valid_raw_name(n) && seen.insert(n.clone()))
                    .take(MAX_CHILDREN + 1)
                    .collect();
                let handle = self.next_handle;
                self.next_handle = self.next_handle.wrapping_add(1);
                self.listings.insert(
                    handle,
                    Listing {
                        app,
                        dir: path,
                        names,
                    },
                );
                Ok(Reply::Handle(handle))
            }
            Cmd::ListNext { handle, max } => {
                let mut listing = self
                    .listings
                    .remove(&handle)
                    .ok_or_else(|| IosFail::new(Fail::Other, "the listing was closed"))?;
                let client = self.client(listing.app.as_deref()).await?;
                let mut items = Vec::new();
                while items.len() < max.clamp(1, CHUNK) {
                    let Some(name) = listing.names.pop_front() else {
                        break;
                    };
                    let path = format!("{}/{}", listing.dir.trim_end_matches('/'), name);
                    let info = match limited(REQUEST_TIMEOUT, client.get_file_info_raw(path)).await
                    {
                        Ok(kvs) => parse_info(&kvs),
                        Err(e) => {
                            let fail = IosFail::from_idevice(&e);
                            if fail.is_fatal() {
                                return Err(fail);
                            }
                            // One entry the device would not describe is still listed.
                            RawInfo::unknown()
                        }
                    };
                    items.push(RawEntry { name, info });
                }
                let done = listing.names.is_empty();
                if !done {
                    self.listings.insert(handle, listing);
                }
                Ok(Reply::Entries { items, done })
            }
            Cmd::ListClose { handle } => {
                self.listings.remove(&handle);
                Ok(Reply::Handle(handle))
            }
            Cmd::Fetch {
                app,
                path,
                mut file,
                limit,
                expected,
            } => {
                let client = self.client(app.as_deref()).await?;
                let mut fd =
                    idev(limited(REQUEST_TIMEOUT, client.open(path, AfcFopenMode::RdOnly)).await)?;
                let mut total = 0u64;
                // The loop runs in a block so the handle is closed on every way out (a handle
                // left open stays open on the device until the connection ends).
                let copied: WResult<()> = async {
                    // Bounded: each pass reads at least one byte, and `limit` caps the total.
                    loop {
                        let chunk = idev(limited(REQUEST_TIMEOUT, fd.read_n(READ_CHUNK)).await)?;
                        if chunk.is_empty() {
                            return Ok(());
                        }
                        total = total.saturating_add(chunk.len() as u64);
                        if total > limit {
                            return Err(IosFail::new(
                                Fail::TooLarge,
                                "the device sent more than it declared",
                            ));
                        }
                        file.write_all(&chunk).map_err(|e| {
                            IosFail::new(Fail::Other, format!("writing the copy: {e}"))
                        })?;
                        // A closed reply channel means the caller gave up: stop reading.
                        if !send(Reply::Progress(chunk.len() as u64)) {
                            return Err(IosFail::new(Fail::Other, "the caller stopped waiting"));
                        }
                        // Reaching the declared size ends the file (one round trip saved). With
                        // no declared size, a read shorter than asked does; with one, a short
                        // read mid-file is only a short read, and the next one goes on.
                        let short = chunk.len() < READ_CHUNK;
                        match expected {
                            Some(e) if total >= e => return Ok(()),
                            None if short => return Ok(()),
                            _ => {}
                        }
                    }
                }
                .await;
                let _ = limited(REQUEST_TIMEOUT, fd.close()).await;
                copied?;
                if let Some(expected) = expected
                    && total < expected
                {
                    return Err(IosFail::new(Fail::Other, "the device ended the file early"));
                }
                file.flush()
                    .map_err(|e| IosFail::new(Fail::Other, format!("writing the copy: {e}")))?;
                Ok(Reply::Fetched(total))
            }
            Cmd::MakeDir { app, path } => {
                let client = self.client(app.as_deref()).await?;
                if afc_exists(client, &path).await? {
                    return Err(exists_error());
                }
                idev(limited(REQUEST_TIMEOUT, client.mk_dir(path)).await)?;
                Ok(Reply::Done)
            }
            Cmd::Put {
                app,
                path,
                src,
                size,
                mtime,
                cancel,
            } => {
                let mut file = File::open(&src).map_err(|e| {
                    IosFail::new(Fail::Other, format!("reading {}: {e}", src.display()))
                })?;
                let client = self.client(app.as_deref()).await?;
                // AFC has no O_EXCL and its write modes truncate: never open an existing path.
                if afc_exists(client, &path).await? {
                    return Err(exists_error());
                }
                let mut fd = idev(
                    limited(
                        REQUEST_TIMEOUT,
                        client.open(path.clone(), AfcFopenMode::WrOnly),
                    )
                    .await,
                )?;
                let mut buf = vec![0u8; WRITE_CHUNK];
                let mut total = 0u64;
                // The loop runs in a block so the handle is closed on every way out. `Ok(false)`
                // is a stop (cancelled, or the caller gave up). Bounded: each pass moves at least
                // one byte and `size` caps the total.
                let sent: WResult<bool> = async {
                    loop {
                        if cancel.load(Ordering::Acquire) {
                            return Ok(false);
                        }
                        let n = fill(&mut file, &mut buf).map_err(|e| {
                            IosFail::new(Fail::Other, format!("reading {}: {e}", src.display()))
                        })?;
                        if n == 0 {
                            break;
                        }
                        total = total.saturating_add(n as u64);
                        if total > size {
                            return Err(IosFail::new(
                                Fail::Other,
                                "the file grew while it was copied",
                            ));
                        }
                        let chunk = buf.get(..n).unwrap_or_default();
                        idev(limited(REQUEST_TIMEOUT, fd.write_entire(chunk)).await)?;
                        if !send(Reply::Progress(n as u64)) {
                            return Ok(false);
                        }
                    }
                    if total < size {
                        return Err(IosFail::new(
                            Fail::Other,
                            "the file shrank while it was copied",
                        ));
                    }
                    Ok(true)
                }
                .await;
                let closed = limited(REQUEST_TIMEOUT, fd.close()).await;
                let fatal = sent.as_ref().err().is_some_and(IosFail::is_fatal);
                match sent {
                    Ok(true) => {
                        idev(closed)?;
                        if let Some(mtime) = mtime {
                            // Best effort: the copy is right without its date.
                            let _ =
                                limited(REQUEST_TIMEOUT, client.set_file_time(path, mtime)).await;
                        }
                        Ok(Reply::Done)
                    }
                    other => {
                        // A partial file is never left behind (when the device still answers).
                        if !fatal {
                            let _ = limited(REQUEST_TIMEOUT, client.remove(path)).await;
                        }
                        other.map(|_| Reply::Cancelled)
                    }
                }
            }
            Cmd::Delete { app, path, is_dir } => {
                let client = self.client(app.as_deref()).await?;
                if is_dir {
                    idev(limited(DELETE_TIMEOUT, client.remove_all(path)).await)?;
                } else {
                    idev(limited(DELETE_TIMEOUT, client.remove(path)).await)?;
                }
                Ok(Reply::Done)
            }
        }
    }
}

fn worker_main(udid: String, mode: Mode, rx: Receiver<Msg>, ready: Sender<WResult<Opened>>) {
    let rt = match runtime() {
        Ok(rt) => rt,
        Err(text) => {
            let _ = ready.send(Err(IosFail::new(Fail::Other, text)));
            return;
        }
    };
    let mut worker = match rt.block_on(Worker::start(&udid, mode)) {
        Ok((worker, opened)) => {
            if ready.send(Ok(opened)).is_err() {
                return;
            }
            worker
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    // Ends when the last handle drops the sender.
    while let Ok(msg) = rx.recv() {
        let reply = msg.reply;
        let send = |r: Reply| reply.as_ref().is_some_and(|tx| tx.send(r).is_ok());
        let outcome = rt.block_on(worker.handle(msg.cmd, &send));
        match outcome {
            Ok(r) => {
                send(r);
            }
            Err(e) => {
                send(Reply::Failed(e));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// IosFs
// ---------------------------------------------------------------------------------------------

/// The caller's side of the channel to one device's worker.
struct Link {
    tx: Sender<Msg>,
    dead: AtomicBool,
    /// For error messages.
    label: String,
}

impl Link {
    fn dead_error(&self) -> Error {
        IosFail::new(Fail::NotConnected, "the device is not responding").into_error(&self.label)
    }

    /// Sends `cmd` and waits for its answer. Progress messages restart the wait.
    fn request(&self, cmd: Cmd) -> Result<Reply> {
        self.request_op(cmd, REQUEST_TIMEOUT, "reading", &mut |_| {})
    }

    /// As [`Link::request`], for a write: waits at most `wait` without a sign of life, tells
    /// `on_progress` the bytes of every progress message, and words errors as `op`.
    fn request_op(
        &self,
        cmd: Cmd,
        wait: Duration,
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
            match reply_rx.recv_timeout(wait) {
                Ok(Reply::Progress(bytes)) => on_progress(bytes),
                Ok(Reply::Failed(e)) => {
                    if e.is_fatal() {
                        self.dead.store(true, Ordering::Release);
                    }
                    return Err(e.into_error_op(&self.label, op));
                }
                Ok(other) => return Ok(other),
                Err(RecvTimeoutError::Timeout) => {
                    self.dead.store(true, Ordering::Release);
                    return Err(IosFail::new(Fail::TimedOut, "the device did not answer")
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

/// A copy of one file spooled into the cache folder. The file is deleted when the last reader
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
    mode: Mode,
    capacity: Option<u64>,
    free: Option<u64>,
    nodes: Mutex<Interner>,
    folders: Mutex<FolderCache>,
    /// The apps' folders under the virtual root (empty on the media partition).
    app_entries: Vec<(String, NodeId)>,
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

    /// True for the virtual folder that lists the apps.
    fn is_apps_root(&self, rec: &NodeRec) -> bool {
        self.mode == Mode::Apps && rec.app.is_none()
    }
}

/// The media partition of an iPhone or iPad, or its File Sharing apps. Reads go through the
/// [`FileSystem`] trait; writes through the methods of `impl IosFs`.
pub struct IosFs {
    inner: Arc<Inner>,
}

fn start_error(label: &str, e: std::io::Error) -> Error {
    Error::io(
        IoContext::Path {
            op: "starting",
            path: PathBuf::from(label),
        },
        e,
    )
}

fn open_with(
    udid: &str,
    label: String,
    cache: Arc<ExtractionCache>,
    mode: Mode,
) -> Result<Arc<IosFs>> {
    let (tx, rx) = mpsc::channel::<Msg>();
    let (ready_tx, ready_rx) = mpsc::channel();
    let udid = udid.to_owned();
    std::thread::Builder::new()
        .name("ios-device".into())
        .spawn(move || worker_main(udid, mode, rx, ready_tx))
        .map_err(|e| start_error(&label, e))?;
    let opened = match ready_rx.recv_timeout(REQUEST_TIMEOUT) {
        Ok(Ok(opened)) => opened,
        Ok(Err(e)) => return Err(e.into_error(&label)),
        Err(_) => {
            return Err(IosFail::new(Fail::TimedOut, "the device did not open").into_error(&label));
        }
    };
    let root = NodeRec {
        key: "\0root".to_owned(),
        app: None,
        path: "/".to_owned(),
        depth: 0,
        kind: NodeKind::Directory,
        size: None,
        modified: None,
        link_target: None,
    };
    let mut nodes = Interner::new(root, MAX_NODES);
    let mut app_entries = Vec::new();
    if mode == Mode::Apps {
        let mut names = NameSet::new();
        for app in &opened.apps {
            let name = display_name(Some(&app.name), &mut names);
            let node = nodes
                .intern(NodeRec {
                    key: node_key(Some(&app.bundle_id), "/Documents"),
                    app: Some(app.bundle_id.clone()),
                    path: "/Documents".to_owned(),
                    depth: 1,
                    kind: NodeKind::Directory,
                    size: None,
                    modified: None,
                    link_target: None,
                })
                .ok_or_else(|| limit_error("apps on one device", MAX_NODES as u64))?;
            app_entries.push((name, node));
        }
    }
    Ok(Arc::new(IosFs {
        inner: Arc::new(Inner {
            link: Link {
                tx,
                dead: AtomicBool::new(false),
                label: label.clone(),
            },
            label,
            mode,
            capacity: opened.capacity,
            free: opened.free,
            nodes: Mutex::new(nodes),
            folders: Mutex::new(FolderCache::default()),
            app_entries,
            cache,
            live_bytes: Arc::new(AtomicU64::new(0)),
            open_files: Mutex::new(HashMap::new()),
        }),
    }))
}

/// Opens the media partition of device `udid` (DCIM, Downloads, Books, Recordings) over AFC.
/// Blocking (opening a phone can take seconds). File contents are spooled into `cache`'s folder
/// and deleted when the returned source is dropped.
pub fn open_media(udid: &str, label: String, cache: Arc<ExtractionCache>) -> Result<Arc<IosFs>> {
    open_with(udid, label, cache, Mode::Media)
}

/// The photos folder of an iPhone, which `Mode::Photos` shows as its root.
const PHOTOS_ROOT: &str = "/DCIM";

/// What a phone with no `/DCIM` says: locked, not trusting this computer, or no photos yet.
pub const PHOTOS_MISSING: &str =
    "Unlock your iPhone and tap Trust. (A phone with no photos has no photo folder yet.)";

/// Opens the photos of device `udid` (its `/DCIM` folder, as the root of a volume) over AFC.
/// Blocking, like [`open_media`].
pub fn open_photos(udid: &str, label: String, cache: Arc<ExtractionCache>) -> Result<Arc<IosFs>> {
    open_with(udid, label, cache, Mode::Photos)
}

/// Opens the File Sharing apps of device `udid` as a folder per app; entering one opens its
/// Documents folder through house_arrest. Blocking, like [`open_media`].
pub fn open_apps(udid: &str, label: String, cache: Arc<ExtractionCache>) -> Result<Arc<IosFs>> {
    open_with(udid, label, cache, Mode::Apps)
}

impl IosFs {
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

/// The modification time of a host file, in nanoseconds since the epoch.
fn host_mtime_nanos(path: &Path) -> Option<u64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let since = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    u64::try_from(since.as_nanos()).ok().filter(|&n| n > 0)
}

// Writes (x2 §3.7): the same API as `WpdFs`, behind the app's explicit action and confirmation.
impl IosFs {
    /// True while the device answers. (AFC has no read-only flag to ask; a write the device
    /// refuses comes back as an error.)
    pub fn writable(&self) -> bool {
        !self.inner.link.dead.load(Ordering::Acquire)
    }

    /// True while the device answers (same rule as [`IosFs::writable`]).
    pub fn can_delete(&self) -> bool {
        self.writable()
    }

    fn check_writable(&self) -> Result<()> {
        if self.writable() {
            Ok(())
        } else {
            Err(self.inner.link.dead_error())
        }
    }

    fn name_error(&self, name: &str, why: &str) -> Error {
        Error::unsupported(format!(
            "\"{name}\" cannot be used on {}: {why}",
            self.inner.label
        ))
    }

    /// The folder `dir` as a place to write into: not the Apps virtual root.
    fn write_target(&self, dir: NodeId) -> Result<NodeRec> {
        let rec = self.inner.folder_rec(dir)?;
        if self.inner.is_apps_root(&rec) {
            return Err(Error::unsupported(
                "Choose an app's folder first: files can only go into an app's Documents",
            ));
        }
        Ok(rec)
    }

    fn forget_listing(&self, dir: NodeId) {
        self.inner
            .folders
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(dir);
    }

    fn path_error() -> Error {
        limit_error("folder depth or path length", MAX_DEPTH as u64)
    }

    /// Remembers a path the app just created.
    fn intern_created(
        &self,
        parent: &NodeRec,
        path: String,
        depth: usize,
        kind: NodeKind,
        size: Option<u64>,
    ) -> Option<NodeId> {
        self.inner.nodes().intern(NodeRec {
            key: node_key(parent.app.as_deref(), &path),
            app: parent.app.clone(),
            path,
            depth,
            kind,
            size,
            modified: None,
            link_target: None,
        })
    }

    /// Makes the folder `name` in `dir`. Blocking: never from the UI thread. Refuses a name the
    /// device cannot take and a name already in use (the device is asked: AFC would not say).
    pub fn create_folder(&self, dir: NodeId, name: &str) -> Result<NodeId> {
        self.check_writable()?;
        let parent = self.write_target(dir)?;
        check_device_name(name).map_err(|why| self.name_error(name, why))?;
        let path = child_path(&parent.path, parent.depth, name).ok_or_else(Self::path_error)?;
        let reply = self.inner.link.request_op(
            Cmd::MakeDir {
                app: parent.app.clone(),
                path: path.clone(),
            },
            REQUEST_TIMEOUT,
            "creating",
            &mut |_| {},
        );
        self.forget_listing(dir);
        let Reply::Done = reply? else {
            return Err(self.inner.link.dead_error());
        };
        self.intern_created(&parent, path, parent.depth + 1, NodeKind::Directory, None)
            .ok_or_else(|| limit_error("entries on one device", MAX_NODES as u64))
    }

    /// Copies host files and folders into `dir`. Blocking: never from the UI thread.
    ///
    /// The host tree is walked and bounded first, so nothing is written for a tree that is too
    /// large. A top-level name already in `dir` gets a free "name (2)"; nothing is overwritten
    /// (AFC truncates on open, so the device is asked whether a path exists before every write).
    /// `progress` hears bytes after every chunk; returning false cancels: the file being sent is
    /// closed and removed, items already copied stay, and the result is `Error::Cancelled`.
    pub fn copy_in(
        &self,
        dir: NodeId,
        sources: &[PathBuf],
        progress: &dyn Fn(CopyInProgress<'_>) -> bool,
    ) -> Result<CopyInReport> {
        self.check_writable()?;
        let target = self.write_target(dir)?;
        let plan = plan_sources(
            sources,
            PlanLimits {
                max_children: MAX_CHILDREN,
                max_total: MAX_NODES,
                max_depth: MAX_DEPTH,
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
        let result = self.run_copy(&target, &plan, &names, progress);
        // Whatever was written, the folder must be listed again.
        self.forget_listing(dir);
        result
    }

    fn run_copy(
        &self,
        target: &NodeRec,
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
        // The device path and depth of every planned item, in plan order (a folder comes before
        // what is in it).
        let mut made: Vec<(String, usize)> = Vec::with_capacity(plan.items.len());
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
            let (parent_path, parent_depth) = match item.parent {
                None => (target.path.clone(), target.depth),
                Some(p) => made.get(p).cloned().ok_or_else(|| link.dead_error())?,
            };
            let path = child_path(&parent_path, parent_depth, name).ok_or_else(Self::path_error)?;
            let depth = parent_depth + 1;
            if item.is_dir {
                let reply = link.request_op(
                    Cmd::MakeDir {
                        app: target.app.clone(),
                        path: path.clone(),
                    },
                    REQUEST_TIMEOUT,
                    "writing",
                    &mut |_| {},
                )?;
                let Reply::Done = reply else {
                    return Err(link.dead_error());
                };
                report.folders += 1;
            } else {
                let cancel = Arc::new(AtomicBool::new(false));
                let stopped = std::cell::Cell::new(false);
                let base = done;
                let files_done = report.files;
                let sent = std::cell::Cell::new(0u64);
                let reply = link.request_op(
                    Cmd::Put {
                        app: target.app.clone(),
                        path: path.clone(),
                        src: item.path.clone(),
                        size: item.size,
                        mtime: host_mtime_nanos(&item.path),
                        cancel: Arc::clone(&cancel),
                    },
                    REQUEST_TIMEOUT,
                    "writing",
                    &mut |bytes| {
                        sent.set(sent.get().saturating_add(bytes));
                        if !report_progress(base.saturating_add(sent.get()), files_done) {
                            stopped.set(true);
                            cancel.store(true, Ordering::Release);
                        }
                    },
                )?;
                if stopped.get() || matches!(reply, Reply::Cancelled) {
                    return Err(Error::Cancelled);
                }
                let Reply::Done = reply else {
                    return Err(link.dead_error());
                };
                done = done.saturating_add(item.size);
                report.files += 1;
            }
            if item.parent.is_none() {
                // A full table only means the folder is found by listing instead.
                let (kind, size) = if item.is_dir {
                    (NodeKind::Directory, None)
                } else {
                    (NodeKind::File, Some(item.size))
                };
                let _ = self.intern_created(target, path.clone(), depth, kind, size);
                report.names.push(name.clone());
            }
            made.push((path, depth));
        }
        report.bytes = done;
        Ok(report)
    }

    /// Deletes `nodes` and what is in them, one after the other (a folder is one `remove_all`
    /// call, waited for up to [`DELETE_TIMEOUT`]). There is no undo on a device: the app asks
    /// first. Blocking: never from the UI thread. Refuses the root, the Apps virtual root, an
    /// app's folder and each app's Documents root. Stops at the first failure; what was already
    /// deleted stays deleted and is forgotten.
    pub fn delete(&self, nodes: &[NodeId]) -> Result<()> {
        if nodes.is_empty() {
            return Ok(());
        }
        self.check_writable()?;
        let mut seen = HashSet::new();
        let mut unique = Vec::with_capacity(nodes.len());
        for &node in nodes {
            let rec = self.inner.rec(node)?;
            if node == self.root() || self.inner.is_apps_root(&rec) {
                return Err(Error::unsupported("the device itself cannot be deleted"));
            }
            if rec.app.is_some() && rec.path.trim_end_matches('/') == "/Documents" {
                return Err(Error::unsupported(
                    "an app's folder cannot be deleted: delete what is inside it",
                ));
            }
            if seen.insert(node.0) {
                unique.push(node);
            }
        }
        for node in unique {
            // A node below a folder that was just deleted is already gone.
            let Some(rec) = self.inner.nodes().get(node).cloned() else {
                continue;
            };
            let reply = self.inner.link.request_op(
                Cmd::Delete {
                    app: rec.app.clone(),
                    path: rec.path.clone(),
                    is_dir: rec.kind == NodeKind::Directory,
                },
                DELETE_WAIT,
                "deleting",
                &mut |_| {},
            );
            // The node table and the listings are locked one after the other, never together.
            let gone =
                matches!(reply, Ok(Reply::Done)).then(|| self.inner.nodes().remove_tree(node));
            let mut folders = self
                .inner
                .folders
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            match reply {
                Ok(Reply::Done) => {
                    folders.forget_nodes(gone.as_deref().unwrap_or_default());
                }
                Ok(_) => {
                    folders.clear();
                    return Err(self.inner.link.dead_error());
                }
                Err(e) => {
                    // Part of a folder may be gone: every listing is read again.
                    folders.clear();
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}

impl FileSystem for IosFs {
    fn info(&self) -> VolumeInfo {
        let mut info = VolumeInfo::new(self.inner.label.clone());
        info.format = Some("AFC");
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
        md.link_target = rec.link_target;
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
        Ok(Box::new(IosDir {
            inner: Arc::clone(&self.inner),
            dir,
            parent: rec,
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
        match rec.kind {
            NodeKind::Directory => return Err(Error::IsADirectory { node: node.0 }),
            NodeKind::File => {}
            // Symlinks are never followed; anything else is not a file either.
            _ => {
                return Err(Error::Unsupported(
                    "this entry on the device is not a regular file".into(),
                ));
            }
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
            app: rec.app,
            path: rec.path,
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

/// A folder listing in progress. One call to `next_batch` is one round trip batch to the device,
/// at most [`CHUNK`] entries, so the first page reaches the caller before the folder is done.
struct IosDir {
    inner: Arc<Inner>,
    dir: NodeId,
    parent: NodeRec,
    handle: Option<u64>,
    names: NameSet,
    seen: usize,
    collected: Vec<(String, NodeId)>,
    finished: bool,
}

impl IosDir {
    fn close(&mut self) {
        self.finished = true;
        if let Some(handle) = self.handle.take() {
            self.inner.link.post(Cmd::ListClose { handle });
        }
    }

    /// The apps' virtual root: every app in one batch, no device round trip.
    fn step_apps_root(&mut self, out: &mut DirBatch) -> Result<DirProgress> {
        for (name, node) in &self.inner.app_entries {
            out.push(DirEntry {
                node: *node,
                name,
                kind: NodeKind::Directory,
                size: None,
                resource_size: None,
                modified: None,
                flags: EntryFlags::EMPTY,
            });
            self.collected.push((name.clone(), *node));
        }
        self.finish();
        Ok(DirProgress::Done)
    }

    fn finish(&mut self) {
        self.inner
            .folders
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .put(self.dir, &self.collected);
        self.collected = Vec::new();
        self.close();
    }

    fn step(&mut self, out: &mut DirBatch, max: usize) -> Result<DirProgress> {
        if self.inner.is_apps_root(&self.parent) {
            return self.step_apps_root(out);
        }
        let handle = match self.handle {
            Some(handle) => handle,
            None => {
                let reply = self.inner.link.request(Cmd::ListOpen {
                    app: self.parent.app.clone(),
                    path: self.parent.path.clone(),
                })?;
                let Reply::Handle(handle) = reply else {
                    return Err(self.inner.link.dead_error());
                };
                self.handle = Some(handle);
                handle
            }
        };
        let reply = self.inner.link.request(Cmd::ListNext {
            handle,
            max: max.min(CHUNK),
        })?;
        let Reply::Entries { items, done } = reply else {
            return Err(self.inner.link.dead_error());
        };
        for item in items {
            if self.seen >= MAX_CHILDREN {
                return Err(limit_error("children in one folder", MAX_CHILDREN as u64));
            }
            self.seen += 1;
            let Some(path) = child_path(&self.parent.path, self.parent.depth, &item.name) else {
                continue;
            };
            let name = display_name(Some(&item.name), &mut self.names);
            let kind = item.info.kind;
            let node = self
                .inner
                .nodes()
                .intern(NodeRec {
                    key: node_key(self.parent.app.as_deref(), &path),
                    app: self.parent.app.clone(),
                    path,
                    depth: self.parent.depth + 1,
                    kind,
                    size: item.info.size,
                    modified: item.info.modified,
                    link_target: item.info.link_target,
                })
                .ok_or_else(|| limit_error("entries on one device", MAX_NODES as u64))?;
            out.push(DirEntry {
                node,
                name: &name,
                kind,
                size: item.info.size,
                resource_size: None,
                modified: item.info.modified,
                flags: EntryFlags::EMPTY,
            });
            self.collected.push((name, node));
        }
        if done {
            self.finish();
            return Ok(DirProgress::Done);
        }
        Ok(DirProgress::More)
    }
}

impl DirStream for IosDir {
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

impl Drop for IosDir {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn dict(pairs: &[(&str, u64)]) -> plist::Dictionary {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), plist::Value::Integer((*v).into())))
            .collect()
    }

    fn kvs(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn storage_is_the_phone_as_sold_and_what_is_free_now() {
        // A 128 GB iPhone as `ideviceinfo -q com.apple.disk_usage` reports it. Settings said about
        // 2 GB free while the purgeable-inclusive figure read ~70 GB.
        let usage = dict(&[
            ("TotalDiskCapacity", 128_000_000_000),
            ("TotalDataCapacity", 118_000_000_000),
            ("TotalDataAvailable", 70_400_000_000),
            ("AmountDataAvailable", 2_100_000_000),
        ]);
        assert_eq!(
            storage_from_disk_usage(&usage),
            Some((128_000_000_000, 2_100_000_000))
        );
        // Without AmountDataAvailable: the purgeable-inclusive figure.
        let usage = dict(&[
            ("TotalDiskCapacity", 64_000_000_000),
            ("TotalDataAvailable", 3_000_000_000),
        ]);
        assert_eq!(
            storage_from_disk_usage(&usage),
            Some((64_000_000_000, 3_000_000_000))
        );
        assert_eq!(
            storage_from_disk_usage(&dict(&[("TotalDataAvailable", 1)])),
            None
        );
        // Free never exceeds capacity.
        let usage = dict(&[("TotalDiskCapacity", 10), ("AmountDataAvailable", 99)]);
        assert_eq!(storage_from_disk_usage(&usage), Some((10, 10)));
        // The AFC fallback is parsed with checks too.
        assert_eq!(
            storage_from_afc_info(&kvs(&[("FSTotalBytes", "100"), ("FSFreeBytes", "40")])),
            Some((100, 40))
        );
        assert_eq!(
            storage_from_afc_info(&kvs(&[("FSTotalBytes", "-1"), ("FSFreeBytes", "40")])),
            None
        );
    }

    #[test]
    fn one_phone_on_usb_and_wifi_is_listed_once_over_usb() {
        let dev = |connection_type, device_id| UsbmuxdDevice {
            connection_type,
            udid: "00008120-A".into(),
            device_id,
        };
        let ip = std::net::IpAddr::from([192, 168, 1, 5]);
        let got = unique_phones(vec![
            dev(Connection::Network(ip), 1),
            dev(Connection::Usb, 2),
        ]);
        assert_eq!(got.len(), 1);
        assert!(matches!(got[0].connection_type, Connection::Usb));
        assert_eq!(got[0].device_id, 2);
    }

    #[test]
    fn device_list_is_capped() {
        let many = (0..MAX_DEVICES + 20)
            .map(|i| UsbmuxdDevice {
                connection_type: Connection::Usb,
                udid: format!("udid-{i}"),
                device_id: i as u32,
            })
            .collect();
        assert_eq!(unique_phones(many).len(), MAX_DEVICES);
    }

    #[test]
    fn errors_map_onto_the_four_states() {
        assert_eq!(
            state_from_error(&IdeviceError::InvalidHostID),
            IosState::TrustRequired
        );
        assert_eq!(
            state_from_error(&IdeviceError::PairingDialogResponsePending),
            IosState::TrustRequired
        );
        assert_eq!(
            state_from_error(&IdeviceError::UserDeniedPairing),
            IosState::NotPaired
        );
        assert_eq!(
            state_from_error(&IdeviceError::DeviceLocked),
            IosState::Locked
        );
        assert_eq!(
            state_from_error(&IdeviceError::PasswordProtected),
            IosState::Locked
        );
        assert!(IosFail::from_idevice(&IdeviceError::DeviceNotFound).is_fatal());
        assert!(IosFail::from_idevice(&IdeviceError::Timeout).is_fatal());
        assert!(!IosFail::from_idevice(&IdeviceError::NotFound).is_fatal());
        assert!(!service_hint().is_empty());
    }

    #[test]
    fn hostile_file_info_gives_sane_values() {
        // Missing everything.
        assert_eq!(parse_info(&HashMap::new()), RawInfo::unknown());
        // Negative and huge sizes, a negative time, a time of zero.
        let info = parse_info(&kvs(&[
            ("st_ifmt", "S_IFREG"),
            ("st_size", "-5"),
            ("st_mtime", "-1"),
        ]));
        assert_eq!(info.kind, NodeKind::File);
        assert_eq!((info.size, info.modified), (None, None));
        let info = parse_info(&kvs(&[
            ("st_ifmt", "S_IFREG"),
            ("st_size", "99999999999999999999999999"),
            ("st_mtime", "0"),
        ]));
        assert_eq!((info.size, info.modified), (None, None));
        let info = parse_info(&kvs(&[
            ("st_ifmt", "S_IFREG"),
            ("st_size", "18446744073709551615"),
            ("st_mtime", "9223372036854775807"),
        ]));
        assert_eq!(info.size, None);
        assert!(info.modified.is_some());
        // A good one, and a folder that claims a size.
        let info = parse_info(&kvs(&[
            ("st_ifmt", "S_IFREG"),
            ("st_size", "1234"),
            ("st_mtime", "1700000000000000000"),
        ]));
        assert_eq!(info.size, Some(1234));
        assert_eq!(
            info.modified.map(Timestamp::unix_nanos),
            Some(1_700_000_000_000_000_000)
        );
        let info = parse_info(&kvs(&[("st_ifmt", "S_IFDIR"), ("st_size", "64")]));
        assert_eq!((info.kind, info.size), (NodeKind::Directory, None));
        // Links keep a bounded target; unknown types are Other.
        let info = parse_info(&kvs(&[("st_ifmt", "S_IFLNK"), ("st_link_target", "/a/b")]));
        assert_eq!(
            (info.kind, info.link_target.as_deref()),
            (NodeKind::Symlink, Some("/a/b"))
        );
        let long = "x".repeat(MAX_RAW_PATH + 1);
        let info = parse_info(&kvs(&[("st_ifmt", "S_IFLNK"), ("st_link_target", &long)]));
        assert_eq!(info.link_target, None);
        assert_eq!(
            parse_info(&kvs(&[("st_ifmt", "S_IFSOCK")])).kind,
            NodeKind::Other
        );
    }

    #[test]
    fn raw_names_and_paths_are_bounded() {
        assert!(valid_raw_name("IMG_0001.HEIC"));
        for bad in ["", ".", "..", "a/b", "a\0b", &"x".repeat(MAX_RAW_NAME + 1)] {
            assert!(!valid_raw_name(bad), "{bad:?}");
        }
        assert_eq!(
            child_path("/DCIM/", 1, "100APPLE").as_deref(),
            Some("/DCIM/100APPLE")
        );
        assert_eq!(child_path("/", 0, "DCIM").as_deref(), Some("/DCIM"));
        assert_eq!(child_path("/a", MAX_DEPTH, "b"), None);
        assert_eq!(child_path("/a", 1, ".."), None);
        let long_dir = format!("/{}", "d".repeat(MAX_RAW_PATH - 3));
        assert_eq!(child_path(&long_dir, 1, "file"), None);
    }

    #[test]
    fn names_are_clean_and_unique() {
        let mut taken = NameSet::new();
        assert_eq!(display_name(Some("a:b"), &mut taken), "a_b");
        let second = display_name(Some("A_B"), &mut taken);
        assert_ne!(second.to_lowercase(), "a_b");
        assert_eq!(display_name(Some("  "), &mut taken), "Unnamed");
        assert!(display_name(None, &mut taken).starts_with("Unnamed"));
    }

    fn app_info(pairs: &[(&str, plist::Value)]) -> plist::Value {
        plist::Value::Dictionary(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )
    }

    fn s(text: &str) -> plist::Value {
        plist::Value::String(text.into())
    }

    #[test]
    fn app_list_keeps_file_sharing_apps_named_and_sorted() {
        let yes = plist::Value::Boolean(true);
        let no = plist::Value::Boolean(false);
        let mut apps = HashMap::new();
        apps.insert(
            "com.b.notes".to_owned(),
            app_info(&[
                ("UIFileSharingEnabled", yes.clone()),
                ("CFBundleDisplayName", s("Zebra Notes")),
                ("CFBundleName", s("Notes")),
            ]),
        );
        apps.insert(
            "com.a.video".to_owned(),
            app_info(&[
                ("UIFileSharingEnabled", yes.clone()),
                ("CFBundleName", s("alpha")),
            ]),
        );
        apps.insert(
            "com.c.bare".to_owned(),
            app_info(&[("UIFileSharingEnabled", yes.clone())]),
        );
        apps.insert(
            "com.d.off".to_owned(),
            app_info(&[("UIFileSharingEnabled", no), ("CFBundleName", s("Off"))]),
        );
        apps.insert(
            "com.e.unset".to_owned(),
            app_info(&[("CFBundleName", s("Unset"))]),
        );
        apps.insert("com.f.notdict".to_owned(), s("garbage"));
        apps.insert(
            "com.g.wrongtype".to_owned(),
            app_info(&[("UIFileSharingEnabled", s("YES"))]),
        );
        apps.insert(
            String::new(),
            app_info(&[("UIFileSharingEnabled", yes.clone())]),
        );
        apps.insert(
            "x".repeat(MAX_APP_STRING + 1),
            app_info(&[("UIFileSharingEnabled", yes)]),
        );
        let got = file_sharing_apps(apps);
        let names: Vec<(&str, &str)> = got
            .iter()
            .map(|a| (a.bundle_id.as_str(), a.name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("com.a.video", "alpha"),
                ("com.c.bare", "com.c.bare"),
                ("com.b.notes", "Zebra Notes"),
            ]
        );
    }

    #[test]
    fn app_list_is_capped() {
        let apps = (0..MAX_APPS + 50)
            .map(|i| {
                (
                    format!("com.app{i}"),
                    app_info(&[("UIFileSharingEnabled", plist::Value::Boolean(true))]),
                )
            })
            .collect();
        assert_eq!(file_sharing_apps(apps).len(), MAX_APPS);
    }

    fn rec(path: &str) -> NodeRec {
        NodeRec {
            key: path.to_owned(),
            app: None,
            path: path.to_owned(),
            depth: 0,
            kind: NodeKind::File,
            size: Some(1),
            modified: None,
            link_target: None,
        }
    }

    #[test]
    fn interner_is_bounded_and_stable() {
        let mut table = Interner::new(rec("/"), 3);
        let a = table.intern(rec("/a")).unwrap();
        assert_eq!(table.intern(rec("/a")), Some(a));
        assert!(table.intern(rec("/b")).is_some());
        assert_eq!(table.intern(rec("/c")), None);
        assert_eq!(table.intern(rec("/a")), Some(a));
        assert!(table.get(NodeId(0)).is_none());
        assert!(table.get(NodeId(99)).is_none());
        assert_eq!(node_key(Some("com.x"), "/Documents"), "com.x\0/Documents");
    }

    /// A filesystem whose worker is gone, for the dead-device behaviour.
    fn dead_fs(mode: Mode) -> (Arc<IosFs>, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "atlas-ios-test-{}-{}",
            std::process::id(),
            SPOOL_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cache = Arc::new(ExtractionCache::new(dir.clone(), 1 << 20).unwrap());
        let (tx, rx) = mpsc::channel::<Msg>();
        drop(rx);
        let mut nodes = Interner::new(
            NodeRec {
                kind: NodeKind::Directory,
                key: "\0root".into(),
                path: "/".into(),
                ..rec("/")
            },
            100,
        );
        nodes.intern(rec("/file.txt")).unwrap();
        let fs = Arc::new(IosFs {
            inner: Arc::new(Inner {
                link: Link {
                    tx,
                    dead: AtomicBool::new(false),
                    label: "Phone".into(),
                },
                label: "Phone".into(),
                mode,
                capacity: None,
                free: None,
                nodes: Mutex::new(nodes),
                folders: Mutex::new(FolderCache::default()),
                app_entries: Vec::new(),
                cache,
                live_bytes: Arc::new(AtomicU64::new(0)),
                open_files: Mutex::new(HashMap::new()),
            }),
        });
        (fs, dir)
    }

    #[test]
    fn a_dead_filesystem_errors_at_once() {
        let (fs, dir) = dead_fs(Mode::Media);
        let started = Instant::now();
        let mut stream = fs.read_dir(fs.root()).unwrap();
        let mut batch = DirBatch::new();
        assert!(stream.next_batch(&mut batch, 10).is_err());
        assert!(fs.inner.link.dead.load(Ordering::Acquire));
        assert!(fs.open(NodeId(2), Stream::Data).is_err());
        assert!(fs.lookup(fs.root(), "file.txt").is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
        // Nothing was left in the cache folder.
        let left = std::fs::read_dir(&dir).unwrap().count();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(left, 0);
    }

    #[test]
    fn the_apps_root_lists_without_the_device() {
        let (fs, dir) = dead_fs(Mode::Apps);
        // No apps: an empty virtual root answers even though the worker is gone.
        let mut stream = fs.read_dir(fs.root()).unwrap();
        let mut batch = DirBatch::new();
        assert_eq!(
            stream.next_batch(&mut batch, 10).unwrap(),
            DirProgress::Done
        );
        assert_eq!(fs.lookup(fs.root(), "nothing").unwrap(), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn writes_into_the_apps_root_and_deletes_of_app_folders_are_refused() {
        let (fs, dir) = dead_fs(Mode::Apps);
        let documents = fs
            .inner
            .nodes()
            .intern(NodeRec {
                key: node_key(Some("com.x"), "/Documents"),
                app: Some("com.x".into()),
                path: "/Documents".into(),
                depth: 1,
                kind: NodeKind::Directory,
                ..rec("/")
            })
            .unwrap();
        // No file or folder goes beside the app folders.
        let err = fs.create_folder(fs.root(), "New").unwrap_err().to_string();
        assert!(err.contains("Choose an app's folder first"), "{err}");
        assert!(fs.copy_in(fs.root(), &[], &|_| true).is_err());
        // Neither the root, nor an app's Documents root can be deleted.
        let err = fs.delete(&[fs.root()]).unwrap_err().to_string();
        assert!(err.contains("cannot be deleted"), "{err}");
        let err = fs.delete(&[documents]).unwrap_err().to_string();
        assert!(err.contains("app's folder"), "{err}");
        // The refusals did not need (or kill) the device.
        assert!(fs.writable());
        assert!(fs.delete(&[]).is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn new_folder_names_and_paths_are_bounded_before_the_device_is_asked() {
        let (fs, dir) = dead_fs(Mode::Media);
        for bad in ["", "a/b", "..", "x:y", &"n".repeat(256)] {
            let err = fs.create_folder(fs.root(), bad);
            assert!(err.is_err(), "{bad:?}");
            assert!(fs.writable(), "{bad:?} must be refused without a request");
        }
        // A folder at the depth limit takes no child.
        let deep = fs
            .inner
            .nodes()
            .intern(NodeRec {
                key: "/deep".into(),
                path: "/deep".into(),
                depth: MAX_DEPTH,
                kind: NodeKind::Directory,
                ..rec("/")
            })
            .unwrap();
        assert!(fs.create_folder(deep, "child").is_err());
        assert!(fs.writable(), "the depth limit is checked before a request");
        // A file is not a folder to write into.
        assert!(fs.create_folder(NodeId(2), "x").is_err());
        assert!(fs.writable());
        // A good name reaches the device, which is gone: an error, and the fs is dead.
        assert!(fs.create_folder(fs.root(), "Fine").is_err());
        assert!(!fs.writable() && !fs.can_delete());
        assert!(fs.delete(&[NodeId(2)]).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn deleted_paths_are_forgotten_with_what_was_below_them() {
        let mut table = Interner::new(rec("/"), 10);
        let dir = |path: &str| NodeRec {
            kind: NodeKind::Directory,
            ..rec(path)
        };
        let a = table.intern(dir("/a")).unwrap();
        let inner = table.intern(rec("/a/b.txt")).unwrap();
        let sibling = table.intern(rec("/ab")).unwrap();
        let gone = table.remove_tree(a);
        assert!(gone.contains(&a) && gone.contains(&inner) && !gone.contains(&sibling));
        assert!(table.get(a).is_none() && table.get(inner).is_none());
        assert!(table.get(sibling).is_some() && table.get(NodeId(1)).is_some());
        assert!(table.remove_tree(a).is_empty());
        let again = table.intern(dir("/a")).unwrap();
        assert_ne!(again, a);
        let mut cache = FolderCache::default();
        cache.put(NodeId(1), &[("a".to_owned(), a)]);
        cache.put(NodeId(7), &[("z".to_owned(), NodeId(9))]);
        cache.forget_nodes(&gone);
        assert!(cache.get(NodeId(1)).is_none() && cache.get(NodeId(7)).is_some());
        assert_eq!(cache.order.len(), 1);
    }

    #[test]
    fn missing_usbmuxd_is_a_distinct_answer_and_quick() {
        // This machine may or may not run usbmuxd: with it, a list (possibly empty) comes back;
        // without it, ServiceMissing. Either way it is quick, and never another error.
        let started = Instant::now();
        let mut named = IosNames::new();
        let result = list_devices(&mut named);
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(
            matches!(result, Ok(_) | Err(IosError::ServiceMissing)),
            "{result:?}"
        );
    }
}
