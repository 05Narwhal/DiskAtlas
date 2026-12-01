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
use std::path::Path;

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

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)] // One hole or one data range is the case.
mod tests {
    use super::*;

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
