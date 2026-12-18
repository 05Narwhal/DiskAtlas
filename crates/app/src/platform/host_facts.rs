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

//! What a copy into NTFS takes from a host item besides its bytes and what `std` tells: all four
//! dates and the holes of a sparse file (`y3-ntfs-write.md` section 11). Blocking.

use std::fs::{File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};

use disk_atlas_lib::fs::{SetTimes, Timestamp};

/// Most data ranges one file's holes are worked out from. A file in more pieces is copied whole.
const MAX_RANGES: usize = 1 << 20;

/// Opens a host folder to ask for its dates, without reading what is in it.
pub fn open_folder(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES,
        };
        std::fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
    }
    #[cfg(not(windows))]
    File::open(path)
}

/// The permissions of a host item as a self-relative security descriptor: owner, group and the
/// access entries, with the protected flag in its control word. No auditing entries (they need a
/// privilege, and a copy does not carry them; Y5 N2b item 7). `None` where the host has no such
/// thing (macOS and Linux), where the item is on FAT or another volume without descriptors, or
/// where the read is refused: the copy then keeps what creating it gave.
pub fn security(path: &Path) -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Security::{
            DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetFileSecurityW,
            OWNER_SECURITY_INFORMATION,
        };
        // No descriptor is larger than this (the engine's own bound); a bigger answer is refused.
        const MAX: usize = disk_atlas_lib::fs::ntfs::security::MAX_DESCRIPTOR;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let info =
            OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        let mut buffer = vec![0u8; 1024];
        // The first call may say how much it needs; a second call with that. Bounded: twice.
        for _ in 0..2 {
            let mut needed = 0u32;
            // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call; `buffer`
            // is writable for the length passed, and `needed` is a valid out pointer.
            #[allow(unsafe_code)]
            let ok = unsafe {
                GetFileSecurityW(
                    wide.as_ptr(),
                    info,
                    buffer.as_mut_ptr().cast(),
                    u32::try_from(buffer.len()).ok()?,
                    &mut needed,
                )
            };
            if ok != 0 {
                buffer.truncate(usize::try_from(needed).ok()?.min(buffer.len()));
                return (!buffer.is_empty()).then_some(buffer);
            }
            let needed = usize::try_from(needed).ok()?;
            if needed <= buffer.len() || needed > MAX {
                return None;
            }
            buffer = vec![0u8; needed];
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// The creation, modification, access and record-change dates of an open item. A date the host
/// does not give is `None`.
pub fn times(file: &File) -> SetTimes {
    #[cfg(windows)]
    if let Some(times) = basic_info_times(file) {
        return times;
    }
    let Ok(md) = file.metadata() else {
        return SetTimes::default();
    };
    SetTimes {
        created: md.created().ok().map(Timestamp::from_system_time),
        modified: md.modified().ok().map(Timestamp::from_system_time),
        accessed: md.accessed().ok().map(Timestamp::from_system_time),
        changed: changed(&md),
    }
}

#[cfg(unix)]
fn changed(md: &Metadata) -> Option<Timestamp> {
    use std::os::unix::fs::MetadataExt;
    let nanos = u32::try_from(md.ctime_nsec()).ok()?;
    Some(Timestamp::from_unix(md.ctime(), nanos))
}

#[cfg(not(unix))]
fn changed(_: &Metadata) -> Option<Timestamp> {
    None
}

/// Windows keeps a change date that `std` does not give.
#[cfg(windows)]
fn basic_info_times(file: &File) -> Option<SetTimes> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandleEx,
    };
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: the handle is open for as long as `file` is borrowed; the buffer is a local
    // `FILE_BASIC_INFO`, the type this information class writes, and its size is passed.
    #[allow(unsafe_code)]
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            std::ptr::from_mut(&mut info).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    (ok != 0).then(|| SetTimes {
        created: filetime(info.CreationTime),
        modified: filetime(info.LastWriteTime),
        accessed: filetime(info.LastAccessTime),
        changed: filetime(info.ChangeTime),
    })
}

/// A FILETIME (100 ns steps since 1601) as a timestamp. Zero and below mean "not recorded".
#[cfg(windows)]
fn filetime(ticks: i64) -> Option<Timestamp> {
    const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    if ticks <= 0 {
        return None;
    }
    let since = ticks.saturating_sub(UNIX_EPOCH_TICKS);
    let nanos = u32::try_from(since.rem_euclid(10_000_000) * 100).ok()?;
    Some(Timestamp::from_unix(since.div_euclid(10_000_000), nanos))
}

/// The holes of the first `len` bytes of a sparse host file, sorted and apart. Empty for a file
/// that is not sparse, and whenever the host cannot say: the copy then writes every byte.
pub fn holes(file: &File, md: &Metadata, len: u64) -> Vec<Range<u64>> {
    if len == 0 || !may_have_holes(md) {
        return Vec::new();
    }
    match data_ranges(file, len) {
        Ok(Some(ranges)) => gaps(ranges, len),
        Ok(None) => Vec::new(),
        Err(error) => {
            tracing::debug!(%error, "the holes of a sparse file could not be read");
            Vec::new()
        }
    }
}

/// What is left of `0..len` once the data `ranges` (in any order, possibly overlapping or past
/// the end) are taken out.
fn gaps(mut ranges: Vec<Range<u64>>, len: u64) -> Vec<Range<u64>> {
    ranges.sort_by_key(|r| r.start);
    let mut out = Vec::new();
    let mut at = 0u64;
    for range in ranges {
        let start = range.start.min(len);
        if start > at {
            out.push(at..start);
        }
        at = at.max(range.end.min(len));
    }
    if at < len {
        out.push(at..len);
    }
    out
}

/// A cheap sign that a file may have holes, so that no other file is asked.
#[cfg(windows)]
fn may_have_holes(md: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_SPARSE_FILE;
    md.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE != 0
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn may_have_holes(md: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    md.blocks().saturating_mul(512) < md.len()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn may_have_holes(_: &Metadata) -> bool {
    false
}

/// The ranges of `0..len` that hold data. `None`: more than [`MAX_RANGES`].
#[cfg(windows)]
fn data_ranges(file: &File, len: u64) -> io::Result<Option<Vec<Range<u64>>>> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        FILE_ALLOCATED_RANGE_BUFFER, FSCTL_QUERY_ALLOCATED_RANGES,
    };
    const AT_ONCE: usize = 512;
    let end = i64::try_from(len).map_err(io::Error::other)?;
    let mut out: Vec<Range<u64>> = Vec::new();
    let mut from = 0i64;
    let mut found = [FILE_ALLOCATED_RANGE_BUFFER::default(); AT_ONCE];
    loop {
        let query = FILE_ALLOCATED_RANGE_BUFFER {
            FileOffset: from,
            Length: end - from,
        };
        let mut bytes = 0u32;
        // SAFETY: the handle is open for as long as `file` is borrowed and was not opened for
        // overlapped use; `query` and `found` are locals of the types this control code reads
        // and writes, their sizes are passed in bytes, and `bytes` receives the count written.
        #[allow(unsafe_code)]
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_QUERY_ALLOCATED_RANGES,
                std::ptr::from_ref(&query).cast(),
                size_of::<FILE_ALLOCATED_RANGE_BUFFER>() as u32,
                found.as_mut_ptr().cast(),
                size_of_val(&found) as u32,
                &mut bytes,
                std::ptr::null_mut(),
            )
        };
        let more = if ok != 0 {
            false
        } else {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_MORE_DATA as i32) {
                return Err(error);
            }
            true
        };
        let count = bytes as usize / size_of::<FILE_ALLOCATED_RANGE_BUFFER>();
        for range in found.iter().take(count) {
            let start = u64::try_from(range.FileOffset).map_err(io::Error::other)?;
            let length = u64::try_from(range.Length).map_err(io::Error::other)?;
            if out.len() >= MAX_RANGES {
                return Ok(None);
            }
            out.push(start..start.saturating_add(length));
        }
        if !more {
            return Ok(Some(out));
        }
        let next = out
            .last()
            .map_or(0, |r| i64::try_from(r.end).unwrap_or(end));
        // A call that gave nothing new would be asked again for ever.
        if next <= from || next >= end {
            return Ok(None);
        }
        from = next;
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn data_ranges(file: &File, len: u64) -> io::Result<Option<Vec<Range<u64>>>> {
    let found = search_data(file, len);
    // The search moves the file's cursor, and the data is read from the start whatever it found.
    rustix::fs::seek(file, rustix::fs::SeekFrom::Start(0))?;
    found
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn search_data(file: &File, len: u64) -> io::Result<Option<Vec<Range<u64>>>> {
    use rustix::fs::{SeekFrom as Seek, seek};
    use rustix::io::Errno;
    let mut out = Vec::new();
    let mut at = 0u64;
    while at < len {
        let start = match seek(file, Seek::Data(at)) {
            Ok(start) => start,
            // No data after `at`.
            Err(Errno::NXIO) => break,
            Err(error) => return Err(error.into()),
        };
        let end = seek(file, Seek::Hole(start))?;
        if end <= start || out.len() >= MAX_RANGES {
            return Ok(None);
        }
        out.push(start..end);
        at = end;
    }
    Ok(Some(out))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn data_ranges(_: &File, _: u64) -> io::Result<Option<Vec<Range<u64>>>> {
    Ok(None)
}

/// The bytes of a file outside its holes, in order: what [`NewFile`](disk_atlas_lib::fs::NewFile)
/// with `holes` reads. A hole is never read.
pub struct SkipHoles<R> {
    inner: R,
    /// The stretches with data still to be read, the next one last.
    data: Vec<Range<u64>>,
    /// Where `inner` stands.
    at: u64,
}

impl<R: Read + Seek> SkipHoles<R> {
    /// `inner` at its start; `holes` sorted, apart and inside `len` (as [`holes`] gives them).
    pub fn new(inner: R, len: u64, holes: &[Range<u64>]) -> Self {
        let mut data = gaps(holes.to_vec(), len);
        data.reverse();
        Self { inner, data, at: 0 }
    }
}

impl<R: Read + Seek> Read for SkipHoles<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let Some(next) = self.data.last_mut() else {
            return Ok(0);
        };
        if self.at != next.start {
            self.inner.seek(SeekFrom::Start(next.start))?;
            self.at = next.start;
        }
        let left = next.end.saturating_sub(next.start);
        let want = usize::try_from(left).unwrap_or(usize::MAX).min(out.len());
        let Some(buf) = out.get_mut(..want) else {
            return Ok(0);
        };
        // A file that grew shorter ends here: the writer sees too few bytes and refuses.
        let got = self.inner.read(buf)?;
        next.start = next.start.saturating_add(got as u64);
        self.at = self.at.saturating_add(got as u64);
        if next.start >= next.end {
            self.data.pop();
        }
        Ok(got)
    }
}

/// A named stream of a host file besides its content: an NTFS alternate data stream, or the
/// Finder info and resource fork of a Mac file under the names Windows and macOS's SMB client
/// give them (`AFP_AfpInfo`, `AFP_Resource`; `y3-ntfs-write.md` section 11).
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))] // Linux has none.
pub struct HostStream {
    /// The stream's name, without a colon.
    pub name: String,
    /// Its length in bytes.
    pub len: u64,
    source: StreamSource,
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
enum StreamSource {
    Path(PathBuf),
    #[cfg(target_os = "macos")]
    Bytes(Vec<u8>),
}

impl HostStream {
    /// Opens the stream for reading from its start.
    pub fn open(&self) -> io::Result<Box<dyn Read>> {
        match &self.source {
            StreamSource::Path(path) => Ok(Box::new(File::open(path)?)),
            #[cfg(target_os = "macos")]
            StreamSource::Bytes(bytes) => Ok(Box::new(io::Cursor::new(bytes.clone()))),
        }
    }
}

/// Most streams one file is asked for: a file with more keeps the first of them.
#[cfg(windows)]
const MAX_STREAMS: usize = 1024;

/// The named streams of a host file (not its content). Empty where the host has none or cannot
/// say; a failure never stops a copy.
pub fn streams(path: &Path) -> Vec<HostStream> {
    #[cfg(windows)]
    return windows_streams(path);
    #[cfg(target_os = "macos")]
    return mac_streams(path);
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = path;
        Vec::new()
    }
}

/// `FindFirstStreamW` lists `::$DATA` for the content and `:name:$DATA` for each stream.
#[cfg(windows)]
fn windows_streams(path: &Path) -> Vec<HostStream> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard,
        WIN32_FIND_STREAM_DATA,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut data = WIN32_FIND_STREAM_DATA::default();
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call, and `data` is a
    // local `WIN32_FIND_STREAM_DATA`, the type `FindStreamInfoStandard` writes.
    #[allow(unsafe_code)]
    let handle = unsafe {
        FindFirstStreamW(
            wide.as_ptr(),
            FindStreamInfoStandard,
            std::ptr::from_mut(&mut data).cast(),
            0,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let mut found = Vec::new();
    // Bounded: at most `MAX_STREAMS` entries are kept and the same number of calls are made.
    for _ in 0..MAX_STREAMS.saturating_mul(2) {
        let end = data
            .cStreamName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(data.cStreamName.len());
        if let Some(name) = stream_name(&String::from_utf16_lossy(&data.cStreamName[..end]))
            && let Ok(len) = u64::try_from(data.StreamSize)
        {
            let mut full = path.as_os_str().to_owned();
            full.push(format!(":{name}"));
            found.push(HostStream {
                name,
                len,
                source: StreamSource::Path(PathBuf::from(full)),
            });
            if found.len() >= MAX_STREAMS {
                break;
            }
        }
        // SAFETY: `handle` came from `FindFirstStreamW` and is closed only below; `data` is as
        // above.
        #[allow(unsafe_code)]
        let more = unsafe { FindNextStreamW(handle, std::ptr::from_mut(&mut data).cast()) };
        if more == 0 {
            break;
        }
    }
    // SAFETY: `handle` is the open find handle from above and is not used again.
    #[allow(unsafe_code)]
    unsafe {
        FindClose(handle);
    }
    found
}

/// The stream name in a `:name:$DATA` entry; `None` for the content (`::$DATA`) and for any other
/// kind of stream.
#[cfg(any(windows, test))]
fn stream_name(entry: &str) -> Option<String> {
    let name = entry.strip_prefix(':')?.strip_suffix(":$DATA")?;
    (!name.is_empty() && !name.contains([':', '\0', '/', '\\'])).then(|| name.to_owned())
}

/// A Mac file's Finder info and resource fork as the streams `AFP_AfpInfo` and `AFP_Resource`.
#[cfg(target_os = "macos")]
fn mac_streams(path: &Path) -> Vec<HostStream> {
    let mut out = Vec::new();
    if let Ok(Some(info)) = xattr::get(path, "com.apple.FinderInfo")
        && let Some(stream) = afp_info(&info)
    {
        out.push(HostStream {
            name: "AFP_AfpInfo".to_owned(),
            len: stream.len() as u64,
            source: StreamSource::Bytes(stream),
        });
    }
    let fork = path.join("..namedfork/rsrc");
    if let Ok(md) = std::fs::metadata(&fork)
        && md.len() > 0
    {
        out.push(HostStream {
            name: "AFP_Resource".to_owned(),
            len: md.len(),
            source: StreamSource::Path(fork),
        });
    }
    out
}

/// The 60-byte `AFP_AfpInfo` stream around 32 bytes of Finder info: the signature `AFP\0`, the
/// version 0x00010000, the file id (zero), the backup date 0x80000000 ("never backed up", what
/// Samba's `vfs_fruit` writes for a new `AfpInfo`), the Finder info at offset 16, then 6 bytes of
/// ProDOS info and 6 reserved bytes (zero). The layout is from the `vfs_fruit` patch notes (size
/// 0x3c, signature and version big-endian), not measured on a Mac. `None` for Finder info that is all zero
/// (nothing to keep) or not 32 bytes.
#[cfg(any(target_os = "macos", test))]
fn afp_info(finder_info: &[u8]) -> Option<Vec<u8>> {
    if finder_info.len() != 32 || finder_info.iter().all(|&b| b == 0) {
        return None;
    }
    let mut stream = vec![0u8; 60];
    stream[0..4].copy_from_slice(b"AFP\0");
    stream[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    stream[12..16].copy_from_slice(&0x8000_0000u32.to_be_bytes());
    stream[16..48].copy_from_slice(finder_info);
    Some(stream)
}

/// A symbolic link or junction on the host, to be made again on the volume.
#[derive(Debug, PartialEq, Eq)]
pub struct HostLink {
    /// The target as stored (relative stays relative), with backslashes.
    pub target: String,
    /// The link points at a folder.
    pub directory: bool,
    /// A junction (a folder redirect with an absolute path).
    pub junction: bool,
}

/// The link at `path` (not followed) when it is a symbolic link or, on Windows, a junction.
/// `None` for any other kind of item and for links that mean nothing on an NTFS volume.
pub fn link(path: &Path) -> Option<HostLink> {
    #[cfg(windows)]
    return windows_link(path);
    #[cfg(unix)]
    return unix_link(path);
    #[cfg(not(any(windows, unix)))]
    {
        let _ = path;
        None
    }
}

#[cfg(unix)]
fn unix_link(path: &Path) -> Option<HostLink> {
    let target = std::fs::read_link(path).ok()?;
    // A path from the host's root means nothing on another volume.
    if target.has_root() {
        return None;
    }
    let directory = std::fs::metadata(path).is_ok_and(|md| md.is_dir());
    Some(HostLink {
        target: target.to_str()?.replace('/', "\\"),
        directory,
        junction: false,
    })
}

#[cfg(windows)]
fn windows_link(path: &Path) -> Option<HostLink> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_GET_REPARSE_POINT;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    let md = std::fs::symlink_metadata(path).ok()?;
    let file = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    // The most a reparse point can hold is 16 KiB.
    let mut buf = vec![0u8; 16 * 1024];
    let mut got = 0u32;
    // SAFETY: the handle is open for as long as `file` is borrowed and was not opened for
    // overlapped use; there is no input buffer, `buf` is a local of the length passed, and `got`
    // receives the count written.
    #[allow(unsafe_code)]
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_GET_REPARSE_POINT,
            std::ptr::null(),
            0,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let value = buf.get(..got as usize)?;
    let (target, junction) = parse_reparse(value)?;
    Some(HostLink {
        target,
        directory: md.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0,
        junction,
    })
}

/// The target and the kind (true: junction) of a symbolic link or junction's reparse buffer
/// (`REPARSE_DATA_BUFFER`). The print name is taken when there is one, else the substitute name
/// without its `\??\` prefix. `None` for any other tag and for a buffer that does not add up.
#[cfg(any(windows, test))]
fn parse_reparse(buf: &[u8]) -> Option<(String, bool)> {
    const SYMLINK: u32 = 0xA000_000C;
    const MOUNT_POINT: u32 = 0xA000_0003;
    let u16_at = |at: usize| -> Option<usize> {
        let b = buf.get(at..at.checked_add(2)?)?;
        Some(usize::from(u16::from_le_bytes([b[0], b[1]])))
    };
    let tag = u32::from_le_bytes(buf.get(0..4)?.try_into().ok()?);
    // After the 8-byte header: four offsets and lengths, then (symbolic links only) 4 flag bytes.
    let (junction, names_at) = match tag {
        SYMLINK => (false, 20usize),
        MOUNT_POINT => (true, 16usize),
        _ => return None,
    };
    let name = |offset_at: usize| -> Option<String> {
        let (offset, len) = (u16_at(offset_at)?, u16_at(offset_at.checked_add(2)?)?);
        let from = names_at.checked_add(offset)?;
        let bytes = buf.get(from..from.checked_add(len)?)?;
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        Some(String::from_utf16_lossy(&units))
    };
    let substitute = name(8)?;
    let print = name(12)?;
    let target = if print.is_empty() {
        substitute
            .strip_prefix("\\??\\")
            .unwrap_or(&substitute)
            .to_owned()
    } else {
        print
    };
    (!target.is_empty() && !target.contains('\0')).then_some((target, junction))
}

/// Which file a handle is and how many names it has: two handles with the same `id` are one
/// file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileId {
    /// The volume and the file's number on it.
    pub id: (u64, u64),
    /// The number of names (hard links) the file has.
    pub links: u32,
}

/// The identity and link count of an open host file; `None` where the host cannot say.
pub fn file_id(file: &File) -> Option<FileId> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the handle is open for as long as `file` is borrowed and `info` is a local of
        // the type this call writes.
        #[allow(unsafe_code)]
        let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
        (ok != 0).then(|| FileId {
            id: (
                u64::from(info.dwVolumeSerialNumber),
                u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
            ),
            links: info.nNumberOfLinks,
        })
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let md = file.metadata().ok()?;
        Some(FileId {
            id: (md.dev(), md.ino()),
            links: u32::try_from(md.nlink()).unwrap_or(u32::MAX),
        })
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = file;
        None
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)] // One hole or one data range is the case.
mod tests {
    use super::*;

    fn reparse_buffer(tag: u32, flags: Option<u32>, substitute: &str, print: &str) -> Vec<u8> {
        let units = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let (sub, prt) = (units(substitute), units(print));
        let mut path = sub.clone();
        path.extend(&prt);
        let mut out = tag.to_le_bytes().to_vec();
        let header = if flags.is_some() { 12 } else { 8 };
        out.extend(((header + path.len()) as u16).to_le_bytes());
        out.extend([0, 0]);
        for v in [0, sub.len(), sub.len(), prt.len()] {
            out.extend((v as u16).to_le_bytes());
        }
        if let Some(flags) = flags {
            out.extend(flags.to_le_bytes());
        }
        out.extend(path);
        out
    }

    #[test]
    fn a_reparse_buffer_gives_its_target_and_kind() {
        let symlink = reparse_buffer(0xA000_000C, Some(1), "target.txt", "target.txt");
        assert_eq!(
            parse_reparse(&symlink),
            Some(("target.txt".to_owned(), false))
        );
        let junction = reparse_buffer(0xA000_0003, None, "\\??\\C:\\dir", "");
        assert_eq!(parse_reparse(&junction), Some(("C:\\dir".to_owned(), true)));
        // Another tag, a buffer cut short, and offsets past the end.
        assert_eq!(
            parse_reparse(&reparse_buffer(0x8000_0017, None, "x", "x")),
            None
        );
        assert_eq!(parse_reparse(&symlink[..22]), None);
        let mut hostile = symlink.clone();
        hostile[8..10].copy_from_slice(&0xFFF0u16.to_le_bytes());
        assert_eq!(parse_reparse(&hostile), None);
        assert_eq!(parse_reparse(&[]), None);
    }

    #[test]
    fn only_named_data_streams_are_streams() {
        assert_eq!(
            stream_name(":Zone.Identifier:$DATA").as_deref(),
            Some("Zone.Identifier")
        );
        assert_eq!(stream_name("::$DATA"), None);
        assert_eq!(stream_name(":x:$INDEX_ALLOCATION"), None);
        assert_eq!(stream_name(":a\\b:$DATA"), None);
        assert_eq!(stream_name("x"), None);
    }

    #[test]
    fn finder_info_becomes_an_afp_stream_of_60_bytes() {
        let info = [7u8; 32];
        let stream = afp_info(&info).unwrap();
        assert_eq!(stream.len(), 60);
        assert_eq!(&stream[..8], b"AFP\0\0\x01\0\0");
        assert_eq!(&stream[8..12], &[0; 4], "file id");
        assert_eq!(&stream[12..16], &[0x80, 0, 0, 0], "backup date: never");
        assert_eq!(&stream[48..], &[0; 12], "ProDOS info and reserved");
        assert_eq!(&stream[16..48], &info);
        assert_eq!(afp_info(&[0u8; 32]), None);
        assert_eq!(afp_info(&info[..31]), None);
    }

    #[test]
    fn gaps_are_what_the_data_ranges_leave() {
        let all = [0..100u64];
        assert_eq!(gaps(Vec::new(), 100), all);
        assert_eq!(gaps(all.to_vec(), 100), []);
        // Out of order, overlapping and past the end.
        let ranges = vec![60..70, 10..20, 15..30, 90..500, 900..901];
        assert_eq!(gaps(ranges, 100), [0..10, 30..60, 70..90]);
        assert_eq!(gaps(vec![u64::MAX - 1..u64::MAX], 100), all);
    }

    #[test]
    fn only_the_bytes_outside_the_holes_are_read() {
        let bytes: Vec<u8> = (0..100u8).collect();
        let holes = [0..10u64, 20..90, 95..100];
        let mut out = Vec::new();
        let source = io::Cursor::new(&bytes);
        SkipHoles::new(source, 100, &holes)
            .read_to_end(&mut out)
            .unwrap();
        let want: Vec<u8> = (10..20u8).chain(90..95).collect();
        assert_eq!(out, want);
        // No holes: the whole file. All hole: nothing.
        let mut out = Vec::new();
        SkipHoles::new(io::Cursor::new(&bytes), 100, &[])
            .read_to_end(&mut out)
            .unwrap();
        assert_eq!(out, bytes);
        let mut out = Vec::new();
        let all = [0..100u64];
        SkipHoles::new(io::Cursor::new(&bytes), 100, &all)
            .read_to_end(&mut out)
            .unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn a_file_without_the_sparse_sign_has_no_holes_and_four_dates() {
        let path = std::env::temp_dir().join(format!("da-facts-{}", std::process::id()));
        std::fs::write(&path, [7u8; 5000]).unwrap();
        let file = File::open(&path).unwrap();
        let md = file.metadata().unwrap();
        assert!(holes(&file, &md, 5000).is_empty());
        let times = times(&file);
        assert!(times.created.is_some() && times.modified.is_some());
        assert!(times.accessed.is_some());
        assert_eq!(times.changed.is_some(), cfg!(any(windows, unix)));
        assert_eq!(
            times.modified,
            md.modified().ok().map(Timestamp::from_system_time)
        );
        drop(file);
        std::fs::remove_file(&path).unwrap();
        // A folder answers too.
        let folder = open_folder(&std::env::temp_dir()).unwrap();
        assert!(super::times(&folder).modified.is_some());
    }
}

#[cfg(all(test, windows))]
mod security_tests {
    use super::security;
    use disk_atlas_lib::fs::ntfs::security::Descriptor;

    /// Y5 N2b item 7: the host's descriptor of a temp file comes back as bytes the engine parses,
    /// with an owner and access entries; a missing path says `None`.
    #[test]
    fn a_host_item_gives_a_descriptor_the_engine_parses() {
        let path = std::env::temp_dir().join(format!("da-sec-{}", std::process::id()));
        std::fs::write(&path, b"x").unwrap();
        let raw = security(&path).expect("the host reads its own temp file");
        std::fs::remove_file(&path).unwrap();
        let parsed = Descriptor::parse(&raw).expect("self-relative, parsed by the engine");
        assert!(parsed.owner.is_some());
        assert!(parsed.dacl.acl().is_some_and(|acl| !acl.aces.is_empty()));
        assert!(security(&std::env::temp_dir().join("da-sec-missing-xyz")).is_none());
    }
}
