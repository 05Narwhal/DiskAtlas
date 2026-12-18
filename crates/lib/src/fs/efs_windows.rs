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

//! The Windows certificate store as an EFS key provider: the file key is unwrapped by
//! Windows with the private key in the user's own store, silently, and the private key is
//! never read, exported or copied (Y5 N2b).
//!
//! Windows' own EFS certificate keeps its key in a legacy (CAPI) container, so the key may
//! come back either as a CNG key or as a CAPI provider; both are handled. CNG takes the
//! wrapped key big-endian, CAPI little-endian, the order EFS stores it in.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Security::Cryptography::{
    CERT_CONTEXT, CERT_FIND_SHA1_HASH, CERT_KEY_PROV_INFO_PROP_ID, CERT_NCRYPT_KEY_SPEC,
    CERT_STORE_OPEN_EXISTING_FLAG, CERT_STORE_PROV_SYSTEM_W, CERT_STORE_READONLY_FLAG,
    CERT_SYSTEM_STORE_CURRENT_USER, CRYPT_ACQUIRE_PREFER_NCRYPT_KEY_FLAG,
    CRYPT_ACQUIRE_SILENT_FLAG, CRYPT_INTEGER_BLOB, CertCloseStore, CertFindCertificateInStore,
    CertFreeCertificateContext, CertGetCertificateContextProperty, CertOpenStore,
    CryptAcquireCertificatePrivateKey, CryptDecrypt, CryptDestroyKey, CryptGetUserKey,
    CryptReleaseContext, NCRYPT_PAD_PKCS1_FLAG, NCRYPT_SILENT_FLAG, NCryptDecrypt,
    NCryptFreeObject, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
};

use atlas_fs_core::error::{Error, Result};
use atlas_ntfs::efs::KeyProvider;

/// The user's `MY` store.
pub struct StoreKeys;

/// A certificate found by hash; freed when dropped.
struct Cert {
    store: *mut c_void,
    cert: *const CERT_CONTEXT,
}

impl Drop for Cert {
    fn drop(&mut self) {
        // SAFETY: `cert` is a context `CertFindCertificateInStore` returned and has not been
        // freed; `store` is the open store it came from; each is released exactly once here.
        unsafe {
            CertFreeCertificateContext(self.cert);
            CertCloseStore(self.store, 0);
        }
    }
}

fn find(thumbprint: &[u8]) -> Option<Cert> {
    let len = u32::try_from(thumbprint.len()).ok().filter(|&n| n == 20)?;
    let name: Vec<u16> = "MY\0".encode_utf16().collect();
    // SAFETY: the provider constant, flags and a NUL-terminated UTF-16 store name that lives
    // across the call are what `CertOpenStore` documents for a system store by name.
    let store = unsafe {
        CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            0,
            0,
            CERT_SYSTEM_STORE_CURRENT_USER
                | CERT_STORE_OPEN_EXISTING_FLAG
                | CERT_STORE_READONLY_FLAG,
            name.as_ptr().cast(),
        )
    };
    if store.is_null() {
        return None;
    }
    let mut hash = thumbprint.to_vec();
    let blob = CRYPT_INTEGER_BLOB {
        cbData: len,
        pbData: hash.as_mut_ptr(),
    };
    // SAFETY: `store` is open; `blob` points at `hash`, which is live and `len` bytes long,
    // for the whole call; a null previous context starts the search.
    let cert = unsafe {
        CertFindCertificateInStore(
            store,
            X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
            0,
            CERT_FIND_SHA1_HASH,
            (&raw const blob).cast(),
            null(),
        )
    };
    if cert.is_null() {
        // SAFETY: `store` is open and not used again.
        unsafe { CertCloseStore(store, 0) };
        return None;
    }
    Some(Cert { store, cert })
}

fn failed(what: &str) -> Error {
    Error::Unsupported(
        format!("the Windows certificate store could not unwrap the EFS key ({what})").into(),
    )
}

impl KeyProvider for StoreKeys {
    fn has_key(&self, thumbprint: &[u8]) -> bool {
        let Some(c) = find(thumbprint) else {
            return false;
        };
        let mut size = 0u32;
        // SAFETY: `c.cert` is a live context; a null buffer with a live size asks only
        // whether the property (a key container is associated) exists.
        unsafe {
            CertGetCertificateContextProperty(
                c.cert,
                CERT_KEY_PROV_INFO_PROP_ID,
                null_mut(),
                &mut size,
            ) != 0
        }
    }

    fn unwrap_key(&self, thumbprint: &[u8], wrapped: &[u8]) -> Result<Option<Vec<u8>>> {
        let Some(c) = find(thumbprint) else {
            return Ok(None);
        };
        let mut handle = 0usize;
        let mut spec = 0u32;
        let mut free = 0i32;
        // SAFETY: `c.cert` is a live context; the out parameters are live, writable locals;
        // the silent flag stops any prompt.
        let ok = unsafe {
            CryptAcquireCertificatePrivateKey(
                c.cert,
                CRYPT_ACQUIRE_SILENT_FLAG | CRYPT_ACQUIRE_PREFER_NCRYPT_KEY_FLAG,
                null(),
                &mut handle,
                &mut spec,
                &mut free,
            )
        };
        if ok == 0 {
            // The certificate has no private key here (a recipient's, or an expired token).
            return Ok(None);
        }
        let result = if spec == CERT_NCRYPT_KEY_SPEC {
            ncrypt_decrypt(handle, wrapped)
        } else {
            capi_decrypt(handle, spec, wrapped)
        };
        if free != 0 {
            // SAFETY: the call above said we own `handle`; it is released once, as the kind
            // of handle it is.
            unsafe {
                if spec == CERT_NCRYPT_KEY_SPEC {
                    NCryptFreeObject(handle);
                } else {
                    CryptReleaseContext(handle, 0);
                }
            }
        }
        result.map(Some)
    }
}

/// CNG: the ciphertext big-endian, PKCS #1 v1.5.
fn ncrypt_decrypt(key: usize, wrapped_be: &[u8]) -> Result<Vec<u8>> {
    let input_len = u32::try_from(wrapped_be.len()).map_err(|_| failed("length"))?;
    let mut out = vec![0u8; wrapped_be.len()];
    let mut done = 0u32;
    // SAFETY: `key` is a live CNG key handle; the input and the output buffer are live
    // slices of the lengths passed; `done` is a live local; no padding info is needed for
    // PKCS #1 v1.5.
    let status = unsafe {
        NCryptDecrypt(
            key,
            wrapped_be.as_ptr(),
            input_len,
            null(),
            out.as_mut_ptr(),
            u32::try_from(out.len()).map_err(|_| failed("length"))?,
            &mut done,
            NCRYPT_PAD_PKCS1_FLAG | NCRYPT_SILENT_FLAG,
        )
    };
    if status != 0 {
        return Err(failed("CNG"));
    }
    out.truncate(usize::try_from(done).unwrap_or(0).min(out.len()));
    Ok(out)
}

/// CAPI: the ciphertext little-endian, as EFS stores it.
fn capi_decrypt(provider: usize, spec: u32, wrapped_be: &[u8]) -> Result<Vec<u8>> {
    let mut buf = wrapped_be.to_vec();
    buf.reverse();
    let mut len = u32::try_from(buf.len()).map_err(|_| failed("length"))?;
    let mut key = 0usize;
    // SAFETY: `provider` is a live CAPI provider handle and `key` a live local.
    if unsafe { CryptGetUserKey(provider, spec, &mut key) } == 0 {
        return Err(failed("CAPI key"));
    }
    // SAFETY: `key` is the live key handle just obtained; `buf` is a live, writable buffer
    // of `len` bytes; the final-block flag is set and there is no hash.
    let ok = unsafe { CryptDecrypt(key, 0, 1, 0, buf.as_mut_ptr(), &mut len) };
    // SAFETY: `key` is live and released once.
    unsafe { CryptDestroyKey(key) };
    if ok == 0 {
        return Err(failed("CAPI"));
    }
    buf.truncate(usize::try_from(len).unwrap_or(0).min(buf.len()));
    Ok(buf)
}
