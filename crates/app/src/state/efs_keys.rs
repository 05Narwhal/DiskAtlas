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

//! What the app says about EFS-encrypted files (NTFS) and the certificates it was given
//! (Y5 N2d). The keys live in `disk_atlas_lib::fs::efs::keyring()`; this is the words, the
//! read of what a file wants, and the `.pfx` import that the Settings page runs.
//!
//! A certificate file's password is only ever held in an `Import` while it is typed and handed
//! to the importer, which drops it when the call returns; nothing here is logged or saved, and
//! `Import` has no derived `Debug` for that reason.

use std::fmt;
use std::path::Path;

use disk_atlas_lib::error::Error;
use disk_atlas_lib::fs::efs::{self, FileKeys, MAX_PFX, SourceInfo, SourceKind};
use disk_atlas_lib::fs::{FileSystem, NodeId};
use gpui::SharedString;

/// Raised when the keyring changed, so a window that shows "key loaded" reads it again.
#[derive(Default)]
pub struct KeysChanged(u64);

impl gpui::Global for KeysChanged {}

impl KeysChanged {
    /// Tells whoever observes the global.
    pub fn announce(cx: &mut gpui::App) {
        let this = cx.default_global::<Self>();
        this.0 = this.0.wrapping_add(1);
    }
}

/// Whether the keyring can open one encrypted file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A loaded certificate matches.
    Loaded,
    /// The file names its certificates and none of them is loaded.
    Missing,
    /// The file's record could not be read: only the flag is known.
    Unknown,
}

/// What the app knows about one encrypted file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encryption {
    /// "Julian(Julian@PC), 3f2a91bc": whose certificate opens the file.
    pub owners: Vec<String>,
    pub recovery: usize,
    pub key: Key,
}

impl Encryption {
    /// What the file records, read off the UI thread; the flag alone when the record does not
    /// read.
    pub fn of(fs: &dyn FileSystem, node: NodeId) -> Self {
        match efs::describe(fs, node) {
            Some(keys) => Self::from_keys(&keys),
            None => Self {
                owners: Vec::new(),
                recovery: 0,
                key: Key::Unknown,
            },
        }
    }

    fn from_keys(keys: &FileKeys) -> Self {
        Self {
            owners: keys
                .owners
                .iter()
                .map(|(name, thumbprint)| {
                    let short = efs::short_thumbprint(thumbprint);
                    if name.is_empty() {
                        short
                    } else {
                        format!("{name}, {short}")
                    }
                })
                .collect(),
            recovery: keys.recovery,
            key: if keys.key_held {
                Key::Loaded
            } else {
                Key::Missing
            },
        }
    }

    /// The value of the "Encrypted" row.
    pub fn line(&self) -> SharedString {
        match self.key {
            Key::Loaded => "EFS. A loaded certificate opens it, so a copy out is readable",
            Key::Missing => {
                "EFS. No loaded certificate opens it: add one in Settings to copy it out"
            }
            Key::Unknown => "EFS. Copy it out with a certificate added in Settings",
        }
        .into()
    }

    /// The value of the "Certificate" row: whose it is, or `None` when the file does not say.
    pub fn certificate(&self) -> Option<SharedString> {
        let mut text = self.owners.join("; ");
        if self.recovery > 0 {
            if !text.is_empty() {
                text.push_str("; ");
            }
            text.push_str(&format!(
                "{} recovery agent{}",
                self.recovery,
                if self.recovery == 1 { "" } else { "s" }
            ));
        }
        (!text.is_empty()).then(|| text.into())
    }
}

/// The words after the item's kind, in the line under its name.
pub const SUBTITLE_WORD: &str = "encrypted";

/// What a file that is encrypted with no certificate to open it says, in place of the engine's
/// words.
pub const REFUSAL: &str = "Encrypted with EFS. Add the owner\u{2019}s certificate in Settings \
     \u{203a} Disks and writing to read it.";

/// What a preview says about an encrypted file when a certificate is loaded: previews of
/// encrypted files are never made on their own (nothing decrypted reaches a cache).
pub const NOT_PREVIEWED: &str = "Encrypted with EFS. Encrypted files are not previewed.";

/// What a file says when certificates are loaded and none of them opens it.
pub const WRONG_KEY: &str = "Encrypted with EFS. None of the loaded certificates opens it: add the \
     owner\u{2019}s certificate in Settings \u{203a} Disks and writing.";

/// The words for a refused read of an EFS file, from what the keyring holds and whether the
/// engine refused because the read was not asked for.
fn words(keys_loaded: bool, not_asked: bool) -> &'static str {
    match (keys_loaded, not_asked) {
        (false, _) => REFUSAL,
        (true, true) => NOT_PREVIEWED,
        (true, false) => WRONG_KEY,
    }
}

/// Why a file that is encrypted would not open, when `error` is the engine's "no key" refusal;
/// the text a notice, a preview or a Problems row shows instead of the raw error.
pub fn refusal(error: &Error) -> Option<&'static str> {
    efs::is_key_error(error).then(|| {
        words(
            !efs::keyring().is_empty(),
            error.to_string().contains(efs::NOT_ASKED),
        )
    })
}

/// An error's text from a copy's failures, with the "no key" refusals put in words.
pub fn reword_failure(text: &str) -> String {
    if text.contains(efs::KEY_ERROR_PREFIX) {
        words(!efs::keyring().is_empty(), text.contains(efs::NOT_ASKED)).to_owned()
    } else {
        text.to_owned()
    }
}

/// The certificates in the keyring, for the Settings page.
pub fn sources() -> Vec<SourceInfo> {
    efs::keyring().sources()
}

/// One line about a certificate source: "backup.pfx", and under it what it holds.
pub fn describe_source(source: &SourceInfo) -> (SharedString, SharedString) {
    let note = match source.kind {
        SourceKind::WindowsStore => {
            "Your Windows certificates. The private keys stay in Windows.".to_owned()
        }
        SourceKind::Pfx => match source.thumbprints.len() {
            0 => "A certificate file".to_owned(),
            1 => format!(
                "Certificate {}",
                efs::short_thumbprint(&source.thumbprints[0])
            ),
            n => format!(
                "{n} certificates, {}\u{2026}",
                efs::short_thumbprint(&source.thumbprints[0])
            ),
        },
    };
    (source.label.clone().into(), note.into())
}

/// Why an import did not finish, in words for the Settings page.
pub fn import_failure(error: &Error) -> SharedString {
    match error {
        Error::WrongPassword => "That password does not open the file.".into(),
        Error::Unsupported(_) | Error::Corrupt(_) => {
            "That is not a certificate file Disk Atlas can read.".into()
        }
        _ => "The certificate file could not be read.".into(),
    }
}

/// A `.pfx` being added: the file's bytes and the password as it is typed. No `Debug`: the
/// password must not reach a log by accident.
pub struct Import {
    pub label: String,
    data: Vec<u8>,
    password: String,
}

impl fmt::Debug for Import {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Import")
            .field("label", &self.label)
            .field("bytes", &self.data.len())
            .finish_non_exhaustive()
    }
}

impl Import {
    /// Reads the file, refusing one that is not a plausible size, and starts with no password.
    pub fn read(path: &Path) -> Result<Self, SharedString> {
        let too_big = || SharedString::from("That file is too large to be a certificate file.");
        let unread = |_| SharedString::from("That file cannot be read.");
        let meta = std::fs::metadata(path).map_err(unread)?;
        if meta.len() > MAX_PFX as u64 {
            return Err(too_big());
        }
        let data = std::fs::read(path).map_err(unread)?;
        if data.len() > MAX_PFX {
            return Err(too_big());
        }
        let label = path.file_name().map_or_else(
            || "certificate".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        );
        Ok(Self {
            label,
            data,
            password: String::new(),
        })
    }

    /// Replaces the password with what has been typed so far.
    pub fn set_password(&mut self, typed: &str) {
        self.password.clear();
        self.password.push_str(typed);
    }

    /// The bytes and password to hand to a background thread; the password leaves with it.
    pub fn take_for_try(&mut self) -> (String, Vec<u8>, String) {
        (
            self.label.clone(),
            self.data.clone(),
            std::mem::take(&mut self.password),
        )
    }
}

/// Adds the certificate to the keyring (slow: the file's key derivation), consuming and
/// dropping the password.
pub fn add_pfx(label: &str, data: &[u8], mut password: String) -> Result<SourceInfo, Error> {
    let added = efs::keyring().add_pfx(label, data, &password);
    // Not zeroing memory (no dependency for it), but the string is emptied and dropped here.
    password.clear();
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_is_not_in_any_debug_output() {
        let dir = std::env::temp_dir().join(format!("efs-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.pfx");
        std::fs::write(&path, b"x").unwrap();
        let mut import = Import::read(&path).unwrap();
        import.set_password("hunter2-secret");
        let shown = format!("{import:?}");
        assert!(!shown.contains("hunter2"), "{shown}");
        let (_, _, taken) = import.take_for_try();
        assert_eq!(taken, "hunter2-secret");
        // After the try is started the importer holds nothing.
        assert!(import.password.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_wrong_or_oversize_file_is_an_error_in_words() {
        let dir = std::env::temp_dir().join(format!("efs-big-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.pfx");
        std::fs::write(&big, vec![0u8; MAX_PFX + 1]).unwrap();
        assert!(Import::read(&big).is_err());
        assert!(Import::read(&dir.join("missing.pfx")).is_err());
        let junk = add_pfx("junk.pfx", b"not a certificate", "x".into()).unwrap_err();
        assert!(import_failure(&junk).contains("certificate file"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_refusal_says_what_to_do_whether_or_not_a_key_is_loaded() {
        assert_eq!(words(false, true), REFUSAL);
        assert_eq!(words(false, false), REFUSAL);
        assert!(words(true, true).contains("not previewed"));
        assert!(
            !words(true, true).contains("copy"),
            "no promise a copy would work"
        );
        assert!(words(true, false).contains("None of the loaded"));
    }

    #[test]
    fn the_rows_say_whether_a_certificate_is_loaded() {
        let missing = Encryption {
            owners: vec!["Julian(Julian@PC), 3f2a91bc".into()],
            recovery: 1,
            key: Key::Missing,
        };
        assert!(missing.line().contains("add one in Settings"));
        let text = missing.certificate().unwrap();
        assert!(text.contains("3f2a91bc") && text.contains("1 recovery agent"));
        let loaded = Encryption {
            key: Key::Loaded,
            ..missing
        };
        assert!(loaded.line().contains("loaded certificate opens it"));
    }
}
