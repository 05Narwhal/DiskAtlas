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

//! Disk image formats. Each one yields a `BlockSource`.
//!
//! [`open`] sniffs the format from the content, never the file name, and
//! opens the image read-only. Raw, UDIF, sparse image, sparse bundle, Android sparse image,
//! DiskCopy 4.2, VHD, VHDX, VDI and VMDK have readers.

use std::io;
use std::path::Path;
use std::sync::Arc;

use crate::error::{Error, IoContext, Result};
use crate::io::block::BlockSource;
use crate::io::file::FileSource;

pub use atlas_dc42 as dc42;
pub use atlas_dmg::{plist, udif};
pub mod raw;
pub use atlas_qcow2 as qcow2;
pub use atlas_simg as simg;
pub use atlas_sparsebundle::{sparsebundle, sparseimage};
pub use atlas_vdi as vdi;
pub use atlas_vhd::{vhd, vhdx};
pub use atlas_vmdk as vmdk;

/// A disk image container format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ImageFormat {
    /// The file is the disk.
    Raw,
    /// An Apple disk image (`.dmg`) with a `koly` trailer.
    Udif,
    /// A folder of band files with an `Info.plist`.
    SparseBundle,
    /// A single-file sparse image (`.sparseimage`).
    SparseImage,
    /// A DiskCopy 4.2 floppy image.
    DiskCopy42,
    /// A VirtualBox disk image (`.vdi`).
    Vdi,
    /// A QEMU disk image (`.qcow2`).
    Qcow2,
    /// A Microsoft virtual hard disk (`.vhd`).
    Vhd,
    /// A Hyper-V virtual disk (`.vhdx`).
    Vhdx,
    /// A VMware virtual disk (`.vmdk`).
    Vmdk,
    /// An Android sparse image (`.img` written by `img2simg`).
    AndroidSparse,
}

impl ImageFormat {
    /// The name shown to the user.
    pub fn name(self) -> &'static str {
        match self {
            Self::Raw => "Raw disk image",
            Self::Udif => "Apple disk image (UDIF)",
            Self::SparseBundle => "Sparse bundle",
            Self::SparseImage => "Sparse image",
            Self::DiskCopy42 => "DiskCopy 4.2",
            Self::Vdi => "VirtualBox disk (VDI)",
            Self::Qcow2 => "QEMU disk (qcow2)",
            Self::Vhd => "Virtual Hard Disk (VHD)",
            Self::Vhdx => "Hyper-V disk (VHDX)",
            Self::Vmdk => "VMware disk (VMDK)",
            Self::AndroidSparse => "Android sparse image",
        }
    }
}

/// An opened disk image: the format it was stored in and the decoded disk.
pub struct Image {
    /// The container format.
    pub format: ImageFormat,
    /// The disk the image presents.
    pub source: Arc<dyn BlockSource>,
}

/// Size of the UDIF `koly` trailer.
const UDIF_TRAILER: usize = 512;
/// Size of the DiskCopy 4.2 header.
const DC42_HEADER: usize = 84;
/// Size of the VHD footer.
const VHD_FOOTER: usize = 512;
/// Descriptor files at or over this size are not VMDK descriptors.
const VMDK_DESCRIPTOR_LIMIT: u64 = 1 << 20;
/// The VDI signature 0xBEDA107F as stored (little-endian).
const VDI_SIGNATURE: [u8; 4] = 0xBEDA_107Fu32.to_le_bytes();

/// Detects the format of the image at `path` from its content.
///
/// A folder with `Info.plist` and a `bands` folder is a sparse bundle; any
/// other folder is an error. A file is sniffed by its signatures, and is
/// raw when none matches. Encrypted images fail with
/// [`Error::Unsupported`].
pub fn detect(path: &Path) -> Result<ImageFormat> {
    if let Some(format) = detect_directory(path)? {
        return Ok(format);
    }
    let source = FileSource::open(path)?;
    sniff(&source)
}

/// Detects the format of the image at `path` and opens it.
///
/// Formats whose reader does not exist yet fail with
/// [`Error::Unsupported`], naming the format. Nothing is opened for writing.
pub fn open(path: &Path) -> Result<Image> {
    let format = detect(path)?;
    let source = match format {
        ImageFormat::Raw => raw::open(path)?,
        ImageFormat::Udif => udif::open(path)?,
        ImageFormat::SparseImage => sparseimage::open(path)?,
        ImageFormat::SparseBundle => sparsebundle::open(path)?,
        ImageFormat::DiskCopy42 => dc42::open(path)?,
        ImageFormat::Vdi => vdi::open(path)?,
        ImageFormat::Qcow2 => qcow2::open(path)?,
        ImageFormat::Vhd => vhd::open(path)?,
        ImageFormat::Vhdx => vhdx::open(path)?,
        ImageFormat::Vmdk => vmdk::open(path)?,
        ImageFormat::AndroidSparse => simg::open(path)?,
    };
    Ok(Image { format, source })
}

/// `Some(SparseBundle)` for a sparse bundle folder, `None` for a file, an
/// error for any other folder or a path that cannot be examined.
fn detect_directory(path: &Path) -> Result<Option<ImageFormat>> {
    let context = || IoContext::Path {
        op: "opening",
        path: path.to_path_buf(),
    };
    let meta = std::fs::metadata(path).map_err(|e| Error::io(context(), e))?;
    if !meta.is_dir() {
        return Ok(None);
    }
    if path.join("Info.plist").is_file() && path.join("bands").is_dir() {
        return Ok(Some(ImageFormat::SparseBundle));
    }
    Err(Error::io(
        context(),
        io::Error::from(io::ErrorKind::IsADirectory),
    ))
}

/// Reads `len` bytes at `offset`, or `None` when the source is too short.
fn read_range(source: &dyn BlockSource, offset: u64, len: usize) -> Result<Option<Vec<u8>>> {
    let wanted = u64::try_from(len).unwrap_or(u64::MAX);
    match offset.checked_add(wanted) {
        Some(end) if end <= source.len() => {}
        _ => return Ok(None),
    }
    let mut buf = vec![0u8; len];
    source.read_at(offset, &mut buf)?;
    Ok(Some(buf))
}

/// Names the format of a file from its first and last bytes.
fn sniff(source: &dyn BlockSource) -> Result<ImageFormat> {
    let len = source.len();

    // UDIF: the last 512 bytes start with "koly". Files shorter than the
    // trailer cannot be UDIF.
    if let Some(start) = len.checked_sub(UDIF_TRAILER as u64)
        && let Some(trailer) = read_range(source, start, UDIF_TRAILER)?
        && trailer.starts_with(b"koly")
    {
        return Ok(ImageFormat::Udif);
    }

    // Encrypted images: "encrcdsa" starts the file, or "cdsaencr" ends it.
    if let Some(head) = read_range(source, 0, 8)?
        && head == b"encrcdsa"
    {
        return Err(encrypted());
    }
    if let Some(start) = len.checked_sub(8)
        && let Some(tail) = read_range(source, start, 8)?
        && tail == b"cdsaencr"
    {
        return Err(encrypted());
    }

    let head_len = DC42_HEADER.min(usize::try_from(len).unwrap_or(DC42_HEADER));
    let head = read_range(source, 0, head_len)?.unwrap_or_default();

    if head.starts_with(b"sprs") {
        return Ok(ImageFormat::SparseImage);
    }
    if is_dc42(&head, len) {
        return Ok(ImageFormat::DiskCopy42);
    }
    // VDI: the text "<<< " starts the file and the signature 0xBEDA107F
    // (little-endian) sits at byte 64.
    if head.starts_with(b"<<< ") && head.get(64..68) == Some(&VDI_SIGNATURE[..]) {
        return Ok(ImageFormat::Vdi);
    }
    // Android sparse image: the magic 0xED26FF3A starts the file.
    if simg::sniff(&head) {
        return Ok(ImageFormat::AndroidSparse);
    }
    // qcow2: the magic "QFI\xfb" starts the file.
    if head.starts_with(b"QFI\xfb") {
        return Ok(ImageFormat::Qcow2);
    }
    // VHDX: the file type identifier "vhdxfile" starts the file.
    if head.starts_with(b"vhdxfile") {
        return Ok(ImageFormat::Vhdx);
    }
    // VMDK: a sparse extent ("KDMV"), the ESX sparse "COWD" (refused by the
    // reader with a clear message), or a small text descriptor.
    if head.starts_with(b"KDMV") || head.starts_with(b"COWD") || is_vmdk_descriptor(source, len)? {
        return Ok(ImageFormat::Vmdk);
    }
    // VHD: the footer cookie "conectix" starts the last 512 bytes (every
    // VHD) or the first 512 (the copy dynamic disks keep at the start).
    if head.starts_with(b"conectix") {
        return Ok(ImageFormat::Vhd);
    }
    if let Some(start) = len.checked_sub(VHD_FOOTER as u64)
        && let Some(cookie) = read_range(source, start, 8)?
        && cookie == b"conectix"
    {
        return Ok(ImageFormat::Vhd);
    }
    Ok(ImageFormat::Raw)
}

/// True for a file under 1 MiB whose first 4 KiB, as text, start with the
/// VMDK descriptor comment `# Disk DescriptorFile`.
fn is_vmdk_descriptor(source: &dyn BlockSource, len: u64) -> Result<bool> {
    const START: &[u8] = b"# Disk DescriptorFile";
    if len >= VMDK_DESCRIPTOR_LIMIT || len < START.len() as u64 {
        return Ok(false);
    }
    let want = usize::try_from(len.min(4096)).unwrap_or(4096);
    let Some(head) = read_range(source, 0, want)? else {
        return Ok(false);
    };
    let text = head.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&head);
    let text = text.trim_ascii_start();
    Ok(text.starts_with(START))
}

fn encrypted() -> Error {
    Error::unsupported("encrypted disk images")
}

/// DiskCopy 4.2: a Pascal name length of 1 to 63 at byte 0, the "private"
/// word 0x0100 (big-endian) at byte 82, and a data size (big-endian u32 at
/// byte 64) that fits in the file after the 84-byte header.
fn is_dc42(head: &[u8], file_len: u64) -> bool {
    let (Some(&name_len), Some(private), Some(data_size)) = (
        head.first(),
        head.get(82..84).and_then(|b| <[u8; 2]>::try_from(b).ok()),
        head.get(64..68).and_then(|b| <[u8; 4]>::try_from(b).ok()),
    ) else {
        return false;
    };
    let Some(room) = file_len.checked_sub(DC42_HEADER as u64) else {
        return false;
    };
    (1..=63).contains(&name_len)
        && u16::from_be_bytes(private) == 0x0100
        && u64::from(u32::from_be_bytes(data_size)) <= room
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    /// A unique path under the system temp directory, removed on drop
    /// whether it holds a file or a folder.
    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let n = COUNTER.fetch_add(1, Ordering::SeqCst);
            Self(
                std::env::temp_dir()
                    .join(format!("disk-atlas-image-test-{}-{n}", std::process::id())),
            )
        }

        fn file(bytes: &[u8]) -> Self {
            let temp = Self::new();
            std::fs::write(&temp.0, bytes).unwrap();
            temp
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn zeros_with(len: usize, parts: &[(usize, &[u8])]) -> Vec<u8> {
        let mut buf = vec![0u8; len];
        for (offset, bytes) in parts {
            buf[*offset..*offset + bytes.len()].copy_from_slice(bytes);
        }
        buf
    }

    fn dc42_header(data_size: u32) -> Vec<u8> {
        let mut buf = vec![0u8; DC42_HEADER];
        buf[0] = 4;
        buf[1..5].copy_from_slice(b"Disk");
        buf[64..68].copy_from_slice(&data_size.to_be_bytes());
        buf[82..84].copy_from_slice(&[0x01, 0x00]);
        buf
    }

    fn is_unsupported(err: &Error, needle: &str) -> bool {
        matches!(err, Error::Unsupported(text) if text.contains(needle))
    }

    #[test]
    fn raw_file_is_raw_and_reads_back() {
        let data: Vec<u8> = (0..3000usize).map(|i| (i % 253) as u8).collect();
        let tmp = Temp::file(&data);
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::Raw);
        let image = open(&tmp.0).unwrap();
        assert_eq!(image.format, ImageFormat::Raw);
        assert_eq!(image.source.len(), 3000);
        let mut buf = vec![0u8; 100];
        image.source.read_at(1234, &mut buf).unwrap();
        assert_eq!(buf, data[1234..1334]);
    }

    #[test]
    fn empty_and_tiny_files_are_raw() {
        for len in [0usize, 1, 4, 7, 8, 83, 84, 511] {
            let tmp = Temp::file(&vec![0x6Bu8; len]);
            assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::Raw, "len {len}");
        }
        // "koly" at the start of a file shorter than the trailer is not UDIF.
        let tmp = Temp::file(b"koly");
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::Raw);
    }

    #[test]
    fn koly_trailer_is_udif() {
        let bytes = zeros_with(2048, &[(2048 - 512, b"koly")]);
        let tmp = Temp::file(&bytes);
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::Udif);
        // A bare signature with every other field zero is not a usable image.
        assert!(open(&tmp.0).is_err());
        // A file that is exactly the trailer.
        let tmp = Temp::file(&zeros_with(512, &[(0, b"koly")]));
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::Udif);
    }

    #[test]
    fn koly_not_at_the_trailer_start_is_raw() {
        let tmp = Temp::file(&zeros_with(2048, &[(2048 - 511, b"koly")]));
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::Raw);
    }

    #[test]
    fn encrypted_images_are_unsupported() {
        let tmp = Temp::file(&zeros_with(1024, &[(0, b"encrcdsa")]));
        let err = detect(&tmp.0).unwrap_err();
        assert!(is_unsupported(&err, "encrypted disk images"), "{err}");
        let err = open(&tmp.0).err().unwrap();
        assert!(is_unsupported(&err, "encrypted disk images"), "{err}");

        let tmp = Temp::file(&zeros_with(1024, &[(1016, b"cdsaencr")]));
        let err = open(&tmp.0).err().unwrap();
        assert!(is_unsupported(&err, "encrypted disk images"), "{err}");
    }

    #[test]
    fn sparse_image_header() {
        let tmp = Temp::file(&zeros_with(4096, &[(0, b"sprs")]));
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::SparseImage);
        // A bare signature with every other field zero is not a usable image.
        assert!(open(&tmp.0).is_err());
        // The bare signature is enough: no panic on a 4-byte file.
        let tmp = Temp::file(b"sprs");
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::SparseImage);
    }

    #[test]
    fn diskcopy_42_header() {
        let mut bytes = dc42_header(1024);
        bytes.resize(DC42_HEADER + 1024, 0);
        let tmp = Temp::file(&bytes);
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::DiskCopy42);
        let image = open(&tmp.0).unwrap();
        assert_eq!(image.format, ImageFormat::DiskCopy42);
        assert_eq!(image.source.len(), 1024);
        // Data size 0 sniffs as DiskCopy 4.2 but has no disk to open.
        let tmp = Temp::file(&dc42_header(0));
        assert!(open(&tmp.0).is_err());
    }

    #[test]
    fn diskcopy_42_near_misses_are_raw() {
        let sized = |mut bytes: Vec<u8>| {
            bytes.resize(DC42_HEADER + 1024, 0);
            bytes
        };
        // Data size larger than the rest of the file.
        let tmp = Temp::file(&sized(dc42_header(1025)));
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::Raw);
        let tmp = Temp::file(&sized(dc42_header(u32::MAX)));
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::Raw);
        // Name length 0 and 64.
        for name_len in [0u8, 64, 255] {
            let mut bytes = sized(dc42_header(1024));
            bytes[0] = name_len;
            let tmp = Temp::file(&bytes);
            assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::Raw, "{name_len}");
        }
        // Wrong private word.
        let mut bytes = sized(dc42_header(1024));
        bytes[83] = 1;
        let tmp = Temp::file(&bytes);
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::Raw);
        // Header only, nothing after it: data size 0 fits, 1 does not.
        let tmp = Temp::file(&dc42_header(0));
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::DiskCopy42);
        let tmp = Temp::file(&dc42_header(1));
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::Raw);
    }

    #[test]
    fn sparse_bundle_folder() {
        let tmp = Temp::new();
        std::fs::create_dir_all(tmp.0.join("bands")).unwrap();
        std::fs::write(tmp.0.join("Info.plist"), b"<plist/>").unwrap();
        assert_eq!(detect(&tmp.0).unwrap(), ImageFormat::SparseBundle);
        // An empty property list names no band size.
        assert!(open(&tmp.0).is_err());
    }

    #[test]
    fn plain_and_partial_folders_are_errors() {
        let tmp = Temp::new();
        std::fs::create_dir_all(&tmp.0).unwrap();
        for result in [detect(&tmp.0), open(&tmp.0).map(|i| i.format)] {
            match result.unwrap_err() {
                Error::Io {
                    context: IoContext::Path { op, .. },
                    source,
                } => {
                    assert_eq!(op, "opening");
                    assert_eq!(source.kind(), io::ErrorKind::IsADirectory);
                }
                other => panic!("expected an opening error, got {other:?}"),
            }
        }
        // Info.plist without bands, and bands without Info.plist.
        std::fs::write(tmp.0.join("Info.plist"), b"x").unwrap();
        assert!(detect(&tmp.0).is_err());
        std::fs::remove_file(tmp.0.join("Info.plist")).unwrap();
        std::fs::create_dir(tmp.0.join("bands")).unwrap();
        assert!(detect(&tmp.0).is_err());
    }

    #[test]
    fn missing_path_is_an_error() {
        let tmp = Temp::new();
        match detect(&tmp.0).unwrap_err() {
            Error::Io { source, .. } => assert_eq!(source.kind(), io::ErrorKind::NotFound),
            other => panic!("expected NotFound, got {other:?}"),
        }
        assert!(open(&tmp.0).is_err());
    }

    #[test]
    fn vhd_and_vdi_are_sniffed() {
        // A footer at the end, and a cookie at the start (dynamic disks).
        let tail = Temp::file(&zeros_with(2048, &[(2048 - 512, b"conectix")]));
        assert_eq!(detect(&tail.0).unwrap(), ImageFormat::Vhd);
        let head = Temp::file(&zeros_with(2048, &[(0, b"conectix")]));
        assert_eq!(detect(&head.0).unwrap(), ImageFormat::Vhd);
        let off = Temp::file(&zeros_with(2048, &[(2048 - 511, b"conectix")]));
        assert_eq!(detect(&off.0).unwrap(), ImageFormat::Raw);
        // Both need a usable header to open.
        assert!(open(&tail.0).is_err());
        let vdi = Temp::file(&zeros_with(
            1024,
            &[(0, b"<<< Oracle"), (64, &0xBEDA_107Fu32.to_le_bytes())],
        ));
        assert_eq!(detect(&vdi.0).unwrap(), ImageFormat::Vdi);
        assert!(open(&vdi.0).is_err());
        // The signature without the text, and the text without the signature.
        let no_text = Temp::file(&zeros_with(1024, &[(64, &0xBEDA_107Fu32.to_le_bytes())]));
        assert_eq!(detect(&no_text.0).unwrap(), ImageFormat::Raw);
        let no_sig = Temp::file(&zeros_with(1024, &[(0, b"<<< Oracle")]));
        assert_eq!(detect(&no_sig.0).unwrap(), ImageFormat::Raw);
    }

    #[test]
    fn vhdx_and_vmdk_are_sniffed() {
        let vhdx = Temp::file(&zeros_with(1024, &[(0, b"vhdxfile")]));
        assert_eq!(detect(&vhdx.0).unwrap(), ImageFormat::Vhdx);
        assert!(open(&vhdx.0).is_err());
        let kdmv = Temp::file(&zeros_with(1024, &[(0, b"KDMV")]));
        assert_eq!(detect(&kdmv.0).unwrap(), ImageFormat::Vmdk);
        assert!(open(&kdmv.0).is_err());
        let text = b"# Disk DescriptorFile
version=1
createType=\"monolithicFlat\"

RW 8 FLAT \"d-flat.vmdk\" 0
";
        let desc = Temp::file(text);
        assert_eq!(detect(&desc.0).unwrap(), ImageFormat::Vmdk);
        // Text that merely mentions it, and a descriptor over 1 MiB.
        let near = Temp::file(b"hello # Disk DescriptorFile");
        assert_eq!(detect(&near.0).unwrap(), ImageFormat::Raw);
        let mut big = text.to_vec();
        big.resize(1 << 20, b' ');
        let big = Temp::file(&big);
        assert_eq!(detect(&big.0).unwrap(), ImageFormat::Raw);
    }

    #[test]
    fn qcow2_is_sniffed_and_a_damaged_one_is_an_error() {
        let qcow2 = Temp::file(&zeros_with(1024, &[(0, b"QFI\xfb")]));
        assert_eq!(detect(&qcow2.0).unwrap(), ImageFormat::Qcow2);
        // Only the magic: version 0 is not a qcow2 version.
        assert!(open(&qcow2.0).is_err());
        assert_eq!(ImageFormat::Qcow2.name(), "QEMU disk (qcow2)");
    }

    #[test]
    fn android_sparse_is_sniffed_and_opens_as_the_expanded_disk() {
        // Header: 2 blocks of 8 bytes, 2 chunks: one fill chunk and one don't-care chunk.
        let mut bytes = Vec::new();
        bytes.extend(0xED26_FF3Au32.to_le_bytes());
        bytes.extend([1, 0, 0, 0, 28, 0, 12, 0]);
        bytes.extend(8u32.to_le_bytes());
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        bytes.extend([0xC2, 0xCA, 0, 0]);
        bytes.extend(1u32.to_le_bytes());
        bytes.extend(16u32.to_le_bytes());
        bytes.extend([1, 2, 3, 4]);
        bytes.extend([0xC3, 0xCA, 0, 0]);
        bytes.extend(1u32.to_le_bytes());
        bytes.extend(12u32.to_le_bytes());
        let image = Temp::file(&bytes);
        assert_eq!(detect(&image.0).unwrap(), ImageFormat::AndroidSparse);
        let opened = open(&image.0).unwrap();
        assert_eq!(opened.source.len(), 16);
        let mut disk = [0u8; 16];
        opened.source.read_at(0, &mut disk).unwrap();
        assert_eq!(disk, [1, 2, 3, 4, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 0]);
        // The magic alone is a damaged image, not a raw one.
        let damaged = Temp::file(&0xED26_FF3Au32.to_le_bytes());
        assert!(open(&damaged.0).is_err());
    }

    #[test]
    fn format_names() {
        assert_eq!(ImageFormat::Vhd.name(), "Virtual Hard Disk (VHD)");
        assert_eq!(ImageFormat::Vdi.name(), "VirtualBox disk (VDI)");
        assert_eq!(ImageFormat::Vhdx.name(), "Hyper-V disk (VHDX)");
        assert_eq!(ImageFormat::Vmdk.name(), "VMware disk (VMDK)");
        assert_eq!(ImageFormat::Raw.name(), "Raw disk image");
        assert_eq!(ImageFormat::Udif.name(), "Apple disk image (UDIF)");
        assert_eq!(ImageFormat::SparseBundle.name(), "Sparse bundle");
        assert_eq!(ImageFormat::SparseImage.name(), "Sparse image");
        assert_eq!(ImageFormat::DiskCopy42.name(), "DiskCopy 4.2");
    }
}

#[cfg(test)]
mod udif_tests;
