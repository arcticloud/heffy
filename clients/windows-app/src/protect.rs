//! Data only this Windows user can read and only this user's programs can
//! make: DPAPI (`CryptProtectData`) with a label per kind of data as the
//! extra entropy (U3-2, U3-3).
//!
//! What it stops: an edit by hand. Text typed into Notepad or into
//! Credential Manager's "Edit" box is not a DPAPI blob, so it does not
//! unprotect; a blob made for another label (memory into the settings
//! slot) does not either. What it does not stop: a program running as the
//! same user, which can call DPAPI itself.
#![allow(dead_code)]

/// `data` sealed for this user under `label`.
pub fn protect(data: &[u8], label: &str) -> Result<Vec<u8>, String> {
    imp::protect(data, label.as_bytes())
}

/// The data, when `blob` was made by [`protect`] for this user and `label`.
pub fn unprotect(blob: &[u8], label: &str) -> Result<Vec<u8>, String> {
    imp::unprotect(blob, label.as_bytes())
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: b.len() as u32,
            pbData: b.as_ptr() as *mut u8,
        }
    }

    /// Copies and frees what DPAPI returned (wiped first: it may be plain).
    fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        if out.pbData.is_null() {
            return Vec::new();
        }
        // SAFETY: DPAPI allocated `cbData` bytes at `pbData` with LocalAlloc.
        unsafe {
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
            let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
            v
        }
    }

    pub fn protect(data: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        let (input, extra) = (blob(data), blob(entropy));
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: the input blobs point at live slices; DPAPI only reads them.
        unsafe {
            CryptProtectData(
                &input,
                None,
                Some(&extra),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
        .map_err(|e| format!("Windows could not protect the data: {}", e.message()))?;
        Ok(take(out))
    }

    pub fn unprotect(data: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        let (input, extra) = (blob(data), blob(entropy));
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: as above.
        unsafe {
            CryptUnprotectData(
                &input,
                None,
                Some(&extra),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
        .map_err(|_| "not protected data of this Windows user".to_string())?;
        Ok(take(out))
    }
}

/// Product builds off Windows fail closed instead of pretending XOR is DPAPI.
#[cfg(all(not(windows), not(test)))]
mod imp {
    pub fn protect(_: &[u8], _: &[u8]) -> Result<Vec<u8>, String> {
        Err("DPAPI is Windows only".into())
    }

    pub fn unprotect(_: &[u8], _: &[u8]) -> Result<Vec<u8>, String> {
        Err("DPAPI is Windows only".into())
    }
}

/// Test-only stand-in so the OS-neutral controller tests exercise the
/// label-bound blob format on Linux without claiming product protection.
#[cfg(all(test, not(windows)))]
mod imp {
    const MAGIC: &[u8] = b"heffy-protect\0";

    pub fn protect(data: &[u8], label: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(MAGIC.len() + 1 + label.len() + data.len());
        out.extend_from_slice(MAGIC);
        out.push(label.len() as u8);
        out.extend_from_slice(label);
        for (i, b) in data.iter().enumerate() {
            let k = label.get(i % label.len().max(1)).copied().unwrap_or(0x5a) ^ (i as u8).wrapping_mul(31);
            out.push(b ^ k);
        }
        Ok(out)
    }

    pub fn unprotect(blob: &[u8], label: &[u8]) -> Result<Vec<u8>, String> {
        let head = MAGIC.len() + 1;
        if blob.len() < head || &blob[..MAGIC.len()] != MAGIC || blob[MAGIC.len()] as usize != label.len() {
            return Err("not protected data for this label".into());
        }
        if blob.len() < head + label.len() || &blob[head..head + label.len()] != label {
            return Err("not protected data for this label".into());
        }
        let data = &blob[head + label.len()..];
        Ok(data
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let k = label.get(i % label.len().max(1)).copied().unwrap_or(0x5a) ^ (i as u8).wrapping_mul(31);
                b ^ k
            })
            .collect())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn only_a_blob_made_here_for_the_same_label_opens() {
        let blob = protect(b"{\"memory_enabled\":false}", "test label").unwrap();
        assert!(!blob.windows(6).any(|w| w == b"memory"), "not readable as text");
        assert_eq!(unprotect(&blob, "test label").unwrap(), b"{\"memory_enabled\":false}");
        assert!(unprotect(&blob, "other label").is_err(), "another label");
        let mut bent = blob.clone();
        let n = bent.len() - 5;
        bent[n] ^= 1;
        assert!(unprotect(&bent, "test label").is_err(), "one bit changed");
        assert!(
            unprotect(b"{\"memory_enabled\":true}", "test label").is_err(),
            "text typed by hand"
        );
        let typed: Vec<u8> = "x".repeat(64).encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(
            unprotect(&typed, "test label").is_err(),
            "what Credential Manager's Edit box stores"
        );
    }
}
