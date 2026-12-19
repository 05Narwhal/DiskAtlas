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

//! The keys for EFS-encrypted NTFS files (Y5 N2b).
//!
//! One [`Keyring`] holds the certificates the user has offered this session: `.pfx` files
//! (opened with a password that is not kept) and, on Windows, the user's own certificate
//! store (the private keys stay inside Windows and are only used to unwrap file keys).
//! Every NTFS volume the engine mounts is given the keyring as its key provider.
//!
//! **A key is only used where the user asked for it.** Unwrapping a file key works only
//! inside [`granted`], which an explicit copy out sets around its own `open`; thumbnails,
//! previews, the search index, checksums and staging for other programs reach the same
//! `open` without it and are refused, so decrypted content is never produced for a cache.
//! Decrypted bytes only ever exist in the buffer of the `read_at` that asked for them.

use std::cell::Cell;
use std::fmt;
use std::sync::{Arc, OnceLock, RwLock};

use atlas_fs_core::error::{Error, Result};
use atlas_fs_core::fs::{FileSystem, NodeId};
use atlas_ntfs::efs::{self, KeyProvider};

/// The largest `.pfx` taken (a certificate with its chain is a few KiB; the file is hostile
/// input until it parses).
pub const MAX_PFX: usize = 1 << 20;

thread_local! {
    static GRANTED: Cell<u32> = const { Cell::new(0) };
}

/// Runs `f` with permission to unwrap EFS keys when `allowed`, on this thread only.
pub fn granted<T>(allowed: bool, f: impl FnOnce() -> T) -> T {
    if !allowed {
        return f();
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            GRANTED.with(|g| g.set(g.get().saturating_sub(1)));
        }
    }
    GRANTED.with(|g| g.set(g.get().saturating_add(1)));
    let _guard = Guard;
    f()
}

fn is_granted() -> bool {
    GRANTED.with(|g| g.get() > 0)
}

/// Where a set of keys came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceKind {
    /// A `.pfx` file the user picked.
    Pfx,
    /// The user's own certificate store (Windows).
    WindowsStore,
}

/// One entry of the keyring, for the settings and the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInfo {
    /// The id to remove it with.
    pub id: u64,
    /// The file name, or "Windows certificates".
    pub label: String,
    /// Where it came from.
    pub kind: SourceKind,
    /// The SHA-1 hashes of the certificates a `.pfx` holds (empty for the store).
    pub thumbprints: Vec<Vec<u8>>,
}

struct Source {
    id: u64,
    label: String,
    kind: SourceKind,
    provider: Arc<dyn KeyProvider>,
    thumbprints: Vec<Vec<u8>>,
}

/// The certificates offered this session. Not persisted: a password is never saved.
#[derive(Default)]
pub struct Keyring {
    sources: RwLock<Vec<Source>>,
    next: std::sync::atomic::AtomicU64,
}

impl fmt::Debug for Keyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.sources()).finish()
    }
}

/// Who can open an encrypted file, and whether the keyring has the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileKeys {
    /// The people whose certificates open the file: the name the file records and the
    /// certificate's SHA-1 hash.
    pub owners: Vec<(String, Vec<u8>)>,
    /// The recovery agents' certificates (usually none).
    pub recovery: usize,
    /// The keyring holds a key for one of them: a copy out would be read.
    pub key_held: bool,
}

/// The certificates the encrypted file `node` wants, read from its `$EFS` record. `None` for a
/// file that is not encrypted, a volume without EFS, or a record that does not parse. Reading
/// the record needs no key and unwraps nothing.
pub fn describe(fs: &dyn FileSystem, node: NodeId) -> Option<FileKeys> {
    let raw = fs.read_xattr(node, "$EFS", efs::MAX_STREAM).ok()??;
    let info = efs::parse(&raw).ok()?;
    let ring = keyring();
    Some(FileKeys {
        owners: info
            .users
            .iter()
            .map(|e| (e.name.clone(), e.thumbprint.clone()))
            .collect(),
        recovery: info.recovery.len(),
        key_held: info.entries().any(|e| ring.has_key(&e.thumbprint)),
    })
}

/// The first eight hex digits of a certificate hash, to tell two certificates apart on screen.
pub fn short_thumbprint(thumbprint: &[u8]) -> String {
    efs::hex(thumbprint.get(..4).unwrap_or(thumbprint))
}

/// True when `error` is the engine saying an encrypted file has no key to open it with.
pub fn is_key_error(error: &Error) -> bool {
    efs::is_key_error(error)
}

/// What every refusal to read an EFS file for want of a key starts with.
pub use atlas_ntfs::efs::KEY_ERROR_PREFIX;

/// What the keyring's refusal says after [`KEY_ERROR_PREFIX`] when a read was not asked for by
/// the user (a preview, a thumbnail, the index), as opposed to there being no key.
pub const NOT_ASKED: &str = "this is not read without being asked to";

/// The process-wide keyring.
pub fn keyring() -> &'static Arc<Keyring> {
    static KEYRING: OnceLock<Arc<Keyring>> = OnceLock::new();
    KEYRING.get_or_init(Arc::default)
}

/// Gives a freshly mounted NTFS volume the keyring.
pub fn attach(fs: &atlas_ntfs::Ntfs) {
    fs.set_key_provider(Some(Arc::clone(keyring()) as Arc<dyn KeyProvider>));
}

/// [`attach`] for a volume mounted for writing.
pub fn attach_write(fs: &atlas_ntfs::write::NtfsWrite) {
    fs.set_key_provider(Some(Arc::clone(keyring()) as Arc<dyn KeyProvider>));
}

impl Keyring {
    fn push(
        &self,
        label: String,
        kind: SourceKind,
        provider: Arc<dyn KeyProvider>,
        thumbprints: Vec<Vec<u8>>,
    ) -> u64 {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.sources
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Source {
                id,
                label,
                kind,
                provider,
                thumbprints,
            });
        id
    }

    /// Adds the keys in a `.pfx` file. The password opens the file and is not kept. A wrong
    /// password is [`Error::WrongPassword`].
    pub fn add_pfx(&self, label: &str, data: &[u8], password: &str) -> Result<SourceInfo> {
        if data.len() > MAX_PFX {
            return Err(Error::Unsupported(
                "that file is too large to be a certificate file".into(),
            ));
        }
        let keys = atlas_ntfs::efs_pfx::PfxKeys::from_pkcs12(data, password)?;
        let thumbprints: Vec<Vec<u8>> = keys.thumbprints().map(<[u8]>::to_vec).collect();
        let id = self.push(
            label.to_string(),
            SourceKind::Pfx,
            Arc::new(keys),
            thumbprints.clone(),
        );
        Ok(SourceInfo {
            id,
            label: label.to_string(),
            kind: SourceKind::Pfx,
            thumbprints,
        })
    }

    /// Adds the user's own certificate store (Windows); `Unsupported` elsewhere. Adding it
    /// twice keeps one.
    pub fn add_windows_store(&self) -> Result<SourceInfo> {
        #[cfg(windows)]
        {
            if let Some(have) = self
                .sources()
                .into_iter()
                .find(|s| s.kind == SourceKind::WindowsStore)
            {
                return Ok(have);
            }
            let label = "Windows certificates".to_string();
            let id = self.push(
                label.clone(),
                SourceKind::WindowsStore,
                Arc::new(super::efs_windows::StoreKeys),
                Vec::new(),
            );
            Ok(SourceInfo {
                id,
                label,
                kind: SourceKind::WindowsStore,
                thumbprints: Vec::new(),
            })
        }
        #[cfg(not(windows))]
        {
            Err(Error::Unsupported(
                "the Windows certificate store is only on Windows".into(),
            ))
        }
    }

    /// Takes one entry out.
    pub fn remove(&self, id: u64) {
        self.sources
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|s| s.id != id);
    }

    /// Takes every entry out.
    pub fn clear(&self) {
        self.sources
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    /// What is in the keyring.
    pub fn sources(&self) -> Vec<SourceInfo> {
        self.sources
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|s| SourceInfo {
                id: s.id,
                label: s.label.clone(),
                kind: s.kind.clone(),
                thumbprints: s.thumbprints.clone(),
            })
            .collect()
    }

    /// True when nothing has been offered yet.
    pub fn is_empty(&self) -> bool {
        self.sources
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }
}

impl KeyProvider for Keyring {
    fn unwrap_key(&self, thumbprint: &[u8], wrapped: &[u8]) -> Result<Option<Vec<u8>>> {
        if !is_granted() {
            return Err(Error::Unsupported(
                format!("{}{NOT_ASKED}", efs::KEY_ERROR_PREFIX).into(),
            ));
        }
        let sources = self
            .sources
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for s in sources.iter() {
            if let Some(key) = s.provider.unwrap_key(thumbprint, wrapped)? {
                return Ok(Some(key));
            }
        }
        Ok(None)
    }

    fn has_key(&self, thumbprint: &[u8]) -> bool {
        self.sources
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|s| s.provider.has_key(thumbprint))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grant_is_scoped_to_the_call_and_the_thread() {
        assert!(!is_granted());
        granted(true, || {
            assert!(is_granted());
            granted(true, || assert!(is_granted()));
            assert!(is_granted());
            std::thread::scope(|s| {
                s.spawn(|| assert!(!is_granted())).join().unwrap();
            });
        });
        assert!(!is_granted());
        granted(false, || assert!(!is_granted()));
    }

    #[test]
    fn a_certificate_file_that_is_not_one_is_an_error_not_a_panic() {
        let ring = Keyring::default();
        assert!(ring.add_pfx("junk.pfx", b"not a pkcs12 file", "x").is_err());
        assert!(ring.add_pfx("empty.pfx", &[], "").is_err());
        assert!(
            ring.add_pfx("huge.pfx", &vec![0x30; MAX_PFX + 1], "x")
                .is_err()
        );
        assert!(ring.is_empty());
    }

    #[test]
    fn an_empty_keyring_holds_no_key_and_refuses_outside_a_grant() {
        let ring = Keyring::default();
        assert!(ring.is_empty() && !ring.has_key(&[1; 20]));
        let e = ring.unwrap_key(&[1; 20], &[0; 256]).unwrap_err();
        assert!(efs::is_key_error(&e), "{e}");
        assert!(
            granted(true, || ring.unwrap_key(&[1; 20], &[0; 256]))
                .unwrap()
                .is_none()
        );
    }
}
