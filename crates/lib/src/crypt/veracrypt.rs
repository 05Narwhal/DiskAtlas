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

//! Encrypted volumes: opening them with a password, read-only.

//! VeraCrypt and TrueCrypt volumes (Y4 C5): a container file, a partition or a disk.
//!
//! A VeraCrypt volume has no signature (it looks like noise), so it is never found by
//! [`crate::fs::probe`]: the person says "this is a VeraCrypt volume" and gives the password, PIM and
//! keyfiles, and these functions unlock it and mount the file system inside. Writing goes through
//! `atlas-veracrypt`'s encrypting device, so every format with a writer row writes through the
//! encryption unchanged; the headers are never written.

use std::sync::Arc;

/// The crate itself, for the fuzz target.
pub use atlas_veracrypt as raw;
#[cfg(feature = "fuzz-util")]
pub use atlas_veracrypt::test_util;
pub use atlas_veracrypt::{Credentials, Decrypted, Family, Info, Options, Prf};

use crate::error::Result;
use crate::fs::FileSystem;
use crate::fs::probe::{Mount, mount, probe};
use crate::fs::writable::mount_writable;
use crate::io::block::{BlockSource, BlockTarget};

/// Unlocks the VeraCrypt or TrueCrypt volume in `source` and mounts the file system inside it for reading.
/// [`crate::error::Error::WrongPassword`] when nothing opens.
pub fn mount_veracrypt(
    source: Arc<dyn BlockSource>,
    credentials: &Credentials<'_>,
    options: &Options,
) -> Result<Arc<dyn FileSystem>> {
    let plain = atlas_veracrypt::open(source)?.unlock_source(credentials, options)?;
    mount_inside(plain)
}

/// Unlocks the volume in `target` and gives its data area as a target that encrypts what is written to it. The
/// header and everything outside the data area are out of reach; nothing is written by the unlock.
pub fn unlock_veracrypt_writable(
    target: Arc<dyn BlockTarget>,
    credentials: &Credentials<'_>,
    options: &Options,
) -> Result<Arc<Decrypted>> {
    atlas_veracrypt::open_writable(target)?.unlock_target(credentials, options)
}

/// As [`unlock_veracrypt_writable`] with the hidden volume protected: `hidden` opens the hidden volume's header,
/// and a write that would touch its bytes is refused.
pub fn unlock_veracrypt_protected(
    target: Arc<dyn BlockTarget>,
    outer: &Credentials<'_>,
    hidden: &Credentials<'_>,
    options: &Options,
) -> Result<Arc<Decrypted>> {
    atlas_veracrypt::open_writable(target)?.unlock_target_protecting(outer, hidden, options)
}

/// Mounts the file system inside the VeraCrypt volume in `target` for writing: [`unlock_veracrypt_writable`],
/// then [`probe`] and [`mount_writable`] on the decrypted target. Nothing is written by the mount.
pub fn mount_veracrypt_writable(
    target: Arc<dyn BlockTarget>,
    credentials: &Credentials<'_>,
    options: &Options,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    let inner = unlock_veracrypt_writable(target, credentials, options)?;
    mount_inner_writable(inner, utc_offset_secs)
}

/// [`mount_veracrypt_writable`] with the hidden volume protected ([`unlock_veracrypt_protected`]).
pub fn mount_veracrypt_protected_writable(
    target: Arc<dyn BlockTarget>,
    outer: &Credentials<'_>,
    hidden: &Credentials<'_>,
    options: &Options,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    let inner = unlock_veracrypt_protected(target, outer, hidden, options)?;
    mount_inner_writable(inner, utc_offset_secs)
}

fn mount_inner_writable(
    inner: Arc<Decrypted>,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    let content = probe(&*inner)?;
    mount_writable(inner, content, utc_offset_secs)
}

/// Probes and mounts what an unlocked volume holds: one file system, not another container.
fn mount_inside(payload: Arc<Decrypted>) -> Result<Arc<dyn FileSystem>> {
    let content = probe(&*payload)?;
    match mount(payload, content)? {
        Some(Mount::Volume(fs)) => Ok(fs),
        Some(_) => Err(crate::error::Error::unsupported(format!(
            "the unlocked volume holds a container ({}) that cannot be opened inside a VeraCrypt volume yet",
            content.format_name()
        ))),
        None => Err(crate::error::Error::unsupported(format!(
            "the unlocked volume holds {}, which has no reader",
            content.format_name()
        ))),
    }
}

/// What a person types for a VeraCrypt volume, in the one string the unlock sheet hands over: the password, the PIM
/// and the keyfile paths, apart by U+001F (a control character a password cannot hold, the sheet filters them out).
/// The keyfiles are read when the volume is opened, on the thread that derives the key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VeraSecret {
    /// The password as typed (may be empty when keyfiles carry the secret).
    pub password: String,
    /// The PIM; 0 is VeraCrypt's default.
    pub pim: u32,
    /// Keyfiles, in the order given (the order does not change the result).
    pub keyfiles: Vec<std::path::PathBuf>,
    /// For writing the outer volume: the hidden volume's password, so that its range is protected. The hidden volume
    /// is opened with this PIM and these keyfiles too (the sheet has one set).
    pub hidden_password: Option<String>,
}

/// Most of a keyfile VeraCrypt reads: its first mebibyte.
pub const KEYFILE_LIMIT: u64 = 1024 * 1024;
/// Most keyfiles taken.
pub const KEYFILES_MAX: usize = 16;
/// Largest PIM taken (VeraCrypt's own limit is much lower for system volumes; the iteration cap guards the rest).
pub const PIM_MAX: u32 = 99_999_999;

const SEPARATOR: char = '\u{1f}';
/// Between the outer volume's fields and the hidden volume's password.
const HIDDEN: char = '\u{1e}';

impl VeraSecret {
    /// The string for the sheet's submit.
    pub fn encode(&self) -> String {
        let mut text = self.password.replace([SEPARATOR, HIDDEN], "");
        text.push(SEPARATOR);
        text.push_str(&self.pim.to_string());
        for path in self.keyfiles.iter().take(KEYFILES_MAX) {
            text.push(SEPARATOR);
            text.push_str(&path.to_string_lossy());
        }
        if let Some(hidden) = &self.hidden_password {
            text.push(HIDDEN);
            text.push_str(&hidden.replace([SEPARATOR, HIDDEN], ""));
        }
        text
    }

    /// The secret in `text` ([`Self::encode`]). A plain password with no separator is taken as the password alone.
    pub fn parse(text: &str) -> Result<Self> {
        let (text, hidden_password) = match text.split_once(HIDDEN) {
            Some((outer, hidden)) => (
                outer,
                Some(hidden.to_owned()).filter(|hidden| !hidden.is_empty()),
            ),
            None => (text, None),
        };
        let mut parts = text.split(SEPARATOR);
        let password = parts.next().unwrap_or_default().to_owned();
        let pim = match parts.next() {
            None | Some("") => 0,
            Some(digits) => digits
                .parse::<u32>()
                .ok()
                .filter(|pim| *pim <= PIM_MAX)
                .ok_or_else(|| {
                    crate::error::Error::unsupported("the PIM is not a number VeraCrypt takes")
                })?,
        };
        let keyfiles: Vec<_> = parts
            .filter(|path| !path.is_empty())
            .map(Into::into)
            .collect();
        if keyfiles.len() > KEYFILES_MAX {
            return Err(crate::error::Error::unsupported(format!(
                "at most {KEYFILES_MAX} keyfiles are taken"
            )));
        }
        Ok(Self {
            password,
            pim,
            keyfiles,
            hidden_password,
        })
    }

    /// Reads the keyfiles (the first mebibyte of each) and runs `then` with the credentials. Blocking.
    pub fn with_credentials<R>(
        &self,
        then: impl FnOnce(&Credentials<'_>) -> Result<R>,
    ) -> Result<R> {
        self.with_both(|outer, _| then(outer))
    }

    /// As [`Self::with_credentials`], with the hidden volume's credentials too when a hidden password was given
    /// (its PIM and keyfiles are the outer volume's).
    pub fn with_both<R>(
        &self,
        then: impl FnOnce(&Credentials<'_>, Option<&Credentials<'_>>) -> Result<R>,
    ) -> Result<R> {
        use std::io::Read;
        let mut bytes: Vec<Vec<u8>> = Vec::with_capacity(self.keyfiles.len());
        for path in &self.keyfiles {
            let mut data = Vec::new();
            std::fs::File::open(path)
                .and_then(|file| file.take(KEYFILE_LIMIT).read_to_end(&mut data))
                .map_err(|error| {
                    crate::error::Error::unsupported(format!(
                        "the keyfile {} could not be read: {error}",
                        path.display()
                    ))
                })?;
            bytes.push(data);
        }
        let views: Vec<&[u8]> = bytes.iter().map(Vec::as_slice).collect();
        let outer = Credentials {
            password: self.password.as_bytes(),
            pim: self.pim,
            keyfiles: &views,
        };
        let hidden = self.hidden_password.as_ref().map(|password| Credentials {
            password: password.as_bytes(),
            pim: self.pim,
            keyfiles: &views,
        });
        let result = then(&outer, hidden.as_ref());
        for data in &mut bytes {
            data.fill(0);
        }
        result
    }
}

/// A volume the person said is VeraCrypt (or TrueCrypt): what unlocks it, as the sidebar's locked row holds it.
/// The secret is the [`VeraSecret`] string; nothing of it is kept.
pub struct VeraCryptLocked {
    source: Arc<dyn BlockSource>,
    options: Options,
    /// The cipher the last successful unlock found (the header says it only once opened).
    cipher: std::sync::Mutex<Option<String>>,
    /// Where the data area must lie in `source` (offset, longest length) for the unlock to succeed.
    area: Option<(u64, u64)>,
}

impl VeraCryptLocked {
    /// The volume in `source` (a partition, a disk or a container file). `options.system` is for a system-encrypted
    /// drive passed whole.
    pub fn new(source: Arc<dyn BlockSource>, options: Options) -> Self {
        Self {
            source,
            options,
            cipher: std::sync::Mutex::new(None),
            area: None,
        }
    }

    /// Only a volume whose data area starts at `start` and is at most `len` bytes long unlocks: a system-encrypted
    /// drive passed whole must open the partition the person chose and nothing else.
    #[must_use]
    pub fn expect_area(mut self, start: u64, len: u64) -> Self {
        self.area = Some((start, len));
        self
    }

    /// The decrypted data area `password` (a [`VeraSecret`] string) opens. Blocking.
    fn plain(&self, password: &str) -> Result<Arc<Decrypted>> {
        let secret = VeraSecret::parse(password)?;
        secret.with_credentials(|credentials| {
            let plain = atlas_veracrypt::open(Arc::clone(&self.source))?
                .unlock_source(credentials, &self.options)?;
            if let Some((start, len)) = self.area
                && (plain.data_offset() != start || plain.len() > len)
            {
                return Err(crate::error::Error::unsupported(
                    "the system-encrypted area is not this partition",
                ));
            }
            if let Ok(mut cipher) = self.cipher.lock() {
                *cipher = Some(plain.info().cipher.clone());
            }
            Ok(plain)
        })
    }
}

impl crate::fs::LockedVolume for VeraCryptLocked {
    fn hint(&self) -> Option<String> {
        None
    }

    fn unlock(&self, password: &str) -> Result<Arc<dyn FileSystem>> {
        mount_inside(self.plain(password)?)
    }

    fn unlock_payload(&self, password: &str) -> Option<Result<Arc<dyn BlockSource>>> {
        Some(
            self.plain(password)
                .map(|plain| plain as Arc<dyn BlockSource>),
        )
    }

    fn cipher(&self) -> Option<String> {
        self.cipher.lock().ok().and_then(|cipher| cipher.clone())
    }
}

#[cfg(test)]
mod secret_tests {
    use super::*;

    #[test]
    fn a_secret_round_trips_and_a_plain_password_is_a_password() {
        let secret = VeraSecret {
            password: "pass word".into(),
            pim: 485,
            keyfiles: vec!["C:\\keys\\a.bin".into(), "b.key".into()],
            hidden_password: Some("inner".into()),
        };
        assert_eq!(VeraSecret::parse(&secret.encode()).unwrap(), secret);
        let plain = VeraSecret::parse("hunter2").unwrap();
        assert_eq!(
            (plain.password.as_str(), plain.pim, plain.keyfiles.len()),
            ("hunter2", 0, 0)
        );
    }

    #[test]
    fn a_hostile_secret_is_refused_or_cut() {
        assert!(VeraSecret::parse("p\u{1f}notanumber").is_err());
        assert!(VeraSecret::parse("p\u{1f}4294967295").is_err());
        let many = format!("p\u{1f}0{}", "\u{1f}k".repeat(KEYFILES_MAX + 1));
        assert!(VeraSecret::parse(&many).is_err());
        let missing = VeraSecret {
            keyfiles: vec!["Z:/does/not/exist.key".into()],
            ..Default::default()
        };
        let error = missing.with_credentials(|_| Ok(())).unwrap_err();
        assert!(error.to_string().contains("keyfile"));
        let embedded = VeraSecret {
            password: "a\u{1f}b".into(),
            ..Default::default()
        };
        assert_eq!(
            VeraSecret::parse(&embedded.encode()).unwrap().password,
            "ab"
        );
    }
}
