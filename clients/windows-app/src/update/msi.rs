//! Versions from Windows Installer: the `ProductVersion` inside a package,
//! and the version of the Heffy that is installed now (by its UpgradeCode).
//!
//! `msi.dll` is loaded only when needed and only from System32
//! (`LOAD_LIBRARY_SEARCH_SYSTEM32`), never from the folder the waiter runs in.

/// `clients/windows/packaging/Heffy.wxs`.
pub const UPGRADE_CODE: &str = "{59AA94A3-7C72-4B4E-AF03-707EBF9E72F8}";

/// "0.3.0", or "0.3.0.0" as Windows Installer may store it, as MAJOR.MINOR.PATCH.
pub fn plain_version(v: &str) -> Option<String> {
    let v = v.trim();
    let v = v
        .strip_suffix(".0")
        .filter(|s| s.matches('.').count() == 2)
        .unwrap_or(v);
    super::version(v).map(|_| v.to_string())
}

/// The `ProductVersion` property of the package at `path`.
pub fn package_version(path: &std::path::Path) -> Option<String> {
    #[cfg(windows)]
    {
        win::package_version(path).and_then(|v| plain_version(&v))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// The newest installed Heffy (any product with Heffy's UpgradeCode).
pub fn installed_version() -> Option<String> {
    #[cfg(windows)]
    {
        win::installed_versions()
            .into_iter()
            .filter_map(|v| plain_version(&v))
            .max_by_key(|v| super::version(v))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The higher of two versions (a malformed one never wins).
pub fn newest(a: &str, b: Option<String>) -> String {
    match b {
        Some(b) if super::is_newer(&b, a) => b,
        _ => a.to_string(),
    }
}

/// Tests: a minimal package database with only a Property table.
#[cfg(all(test, windows))]
pub fn make_package(path: &std::path::Path, version: &str) -> Result<(), String> {
    win::make_package(path, version)
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::OnceLock;

    type Handle = u32;
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
    const ERROR_SUCCESS: u32 = 0;
    const ERROR_MORE_DATA: u32 = 234;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }

    fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain(Some(0)).collect()
    }

    struct Msi {
        open_database: unsafe extern "system" fn(*const u16, *const u16, *mut Handle) -> u32,
        open_view: unsafe extern "system" fn(Handle, *const u16, *mut Handle) -> u32,
        execute: unsafe extern "system" fn(Handle, Handle) -> u32,
        fetch: unsafe extern "system" fn(Handle, *mut Handle) -> u32,
        get_string: unsafe extern "system" fn(Handle, u32, *mut u16, *mut u32) -> u32,
        close: unsafe extern "system" fn(Handle) -> u32,
        #[cfg_attr(not(test), allow(dead_code))]
        commit: unsafe extern "system" fn(Handle) -> u32,
        related: unsafe extern "system" fn(*const u16, u32, u32, *mut u16) -> u32,
        product_info: unsafe extern "system" fn(*const u16, *const u16, *mut u16, *mut u32) -> u32,
    }

    fn msi() -> Option<&'static Msi> {
        static M: OnceLock<Option<Msi>> = OnceLock::new();
        M.get_or_init(|| {
            // SAFETY: System32's msi.dll, kept loaded for the life of the
            // process; each pointer is cast to its documented signature.
            unsafe {
                let m = LoadLibraryExW(
                    wide("msi.dll").as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                );
                if m.is_null() {
                    return None;
                }
                let f = |n: &[u8]| {
                    let p = GetProcAddress(m, n.as_ptr());
                    (!p.is_null()).then_some(p)
                };
                Some(Msi {
                    open_database: std::mem::transmute::<
                        *mut std::ffi::c_void,
                        unsafe extern "system" fn(*const u16, *const u16, *mut u32) -> u32,
                    >(f(b"MsiOpenDatabaseW\0")?),
                    open_view: std::mem::transmute::<
                        *mut std::ffi::c_void,
                        unsafe extern "system" fn(u32, *const u16, *mut u32) -> u32,
                    >(f(b"MsiDatabaseOpenViewW\0")?),
                    execute: std::mem::transmute::<
                        *mut std::ffi::c_void,
                        unsafe extern "system" fn(u32, u32) -> u32,
                    >(f(b"MsiViewExecute\0")?),
                    fetch: std::mem::transmute::<
                        *mut std::ffi::c_void,
                        unsafe extern "system" fn(u32, *mut u32) -> u32,
                    >(f(b"MsiViewFetch\0")?),
                    get_string: std::mem::transmute::<
                        *mut std::ffi::c_void,
                        unsafe extern "system" fn(u32, u32, *mut u16, *mut u32) -> u32,
                    >(f(b"MsiRecordGetStringW\0")?),
                    close: std::mem::transmute::<
                        *mut std::ffi::c_void,
                        unsafe extern "system" fn(u32) -> u32,
                    >(f(b"MsiCloseHandle\0")?),
                    commit: std::mem::transmute::<
                        *mut std::ffi::c_void,
                        unsafe extern "system" fn(u32) -> u32,
                    >(f(b"MsiDatabaseCommit\0")?),
                    related: std::mem::transmute::<
                        *mut std::ffi::c_void,
                        unsafe extern "system" fn(*const u16, u32, u32, *mut u16) -> u32,
                    >(f(b"MsiEnumRelatedProductsW\0")?),
                    product_info: std::mem::transmute::<
                        *mut std::ffi::c_void,
                        unsafe extern "system" fn(*const u16, *const u16, *mut u16, *mut u32) -> u32,
                    >(f(b"MsiGetProductInfoW\0")?),
                })
            }
        })
        .as_ref()
    }

    /// Closes an MSI handle when dropped.
    struct H(Handle);
    impl Drop for H {
        fn drop(&mut self) {
            if self.0 != 0
                && let Some(m) = msi()
            {
                // SAFETY: a handle MSI gave us, closed once.
                unsafe { (m.close)(self.0) };
            }
        }
    }

    fn query(db: Handle, sql: &str) -> Result<H, u32> {
        let m = msi().ok_or(1u32)?;
        let mut view = H(0);
        // SAFETY: a live database handle and a NUL-terminated query.
        unsafe {
            let r = (m.open_view)(db, wide(sql).as_ptr(), &mut view.0);
            if r != ERROR_SUCCESS {
                return Err(r);
            }
            let r = (m.execute)(view.0, 0);
            if r != ERROR_SUCCESS {
                return Err(r);
            }
        }
        Ok(view)
    }

    pub(super) fn package_version(path: &Path) -> Option<String> {
        let m = msi()?;
        let mut db = H(0);
        // SAFETY: MSIDBOPEN_READONLY is the null pointer; out handles are closed by H.
        unsafe {
            if (m.open_database)(wide(path.as_os_str()).as_ptr(), std::ptr::null(), &mut db.0) != ERROR_SUCCESS {
                return None;
            }
            let view = query(db.0, "SELECT `Value` FROM `Property` WHERE `Property`='ProductVersion'").ok()?;
            let mut rec = H(0);
            if (m.fetch)(view.0, &mut rec.0) != ERROR_SUCCESS {
                return None;
            }
            let mut buf = vec![0u16; 64];
            let mut len = buf.len() as u32;
            if (m.get_string)(rec.0, 1, buf.as_mut_ptr(), &mut len) != ERROR_SUCCESS {
                return None;
            }
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    pub(super) fn installed_versions() -> Vec<String> {
        let Some(m) = msi() else { return Vec::new() };
        let code = wide(super::UPGRADE_CODE);
        let mut out = Vec::new();
        for i in 0..16u32 {
            let mut product = [0u16; 39];
            // SAFETY: a 39-character buffer, as the API requires.
            if unsafe { (m.related)(code.as_ptr(), 0, i, product.as_mut_ptr()) } != ERROR_SUCCESS {
                break;
            }
            let mut buf = vec![0u16; 64];
            let mut len = buf.len() as u32;
            // SAFETY: the product code just read and a sized buffer.
            let r = unsafe {
                (m.product_info)(
                    product.as_ptr(),
                    wide("VersionString").as_ptr(),
                    buf.as_mut_ptr(),
                    &mut len,
                )
            };
            if r == ERROR_SUCCESS {
                out.push(String::from_utf16_lossy(&buf[..len as usize]));
            } else if r == ERROR_MORE_DATA {
                continue;
            }
        }
        out
    }

    #[cfg(test)]
    pub(super) fn make_package(path: &Path, version: &str) -> Result<(), String> {
        let m = msi().ok_or("msi.dll is missing")?;
        let mut db = H(0);
        // SAFETY: MSIDBOPEN_CREATE is the pointer value 3; handles are closed by H.
        unsafe {
            let r = (m.open_database)(wide(path.as_os_str()).as_ptr(), 3usize as *const u16, &mut db.0);
            if r != ERROR_SUCCESS {
                return Err(format!("MsiOpenDatabase {r}"));
            }
            query(
                db.0,
                "CREATE TABLE `Property` (`Property` CHAR(72) NOT NULL, `Value` LONGCHAR NOT NULL LOCALIZABLE PRIMARY KEY `Property`)",
            )
            .map_err(|r| format!("create {r}"))?;
            query(
                db.0,
                &format!("INSERT INTO `Property` (`Property`, `Value`) VALUES ('ProductVersion', '{version}')"),
            )
            .map_err(|r| format!("insert {r}"))?;
            let r = (m.commit)(db.0);
            if r != ERROR_SUCCESS {
                return Err(format!("commit {r}"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_from_windows_installer_read_plainly() {
        assert_eq!(plain_version("0.3.0").as_deref(), Some("0.3.0"));
        assert_eq!(plain_version("0.3.0.0").as_deref(), Some("0.3.0"));
        assert_eq!(plain_version("0.3.0.1"), None);
        assert_eq!(plain_version("0.3"), None);
        assert_eq!(newest("0.2.0", Some("0.3.0".into())), "0.3.0");
        assert_eq!(newest("0.3.0", Some("0.2.0".into())), "0.3.0");
        assert_eq!(newest("0.3.0", Some("junk".into())), "0.3.0");
        assert_eq!(newest("0.3.0", None), "0.3.0");
    }

    #[cfg(windows)]
    #[test]
    fn the_version_inside_a_package_is_read() {
        let dir = std::env::temp_dir().join(format!("heffy-msi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("Heffy-windows-x64.msi");
        make_package(&p, "0.3.0").unwrap();
        assert_eq!(package_version(&p).as_deref(), Some("0.3.0"));
        std::fs::write(dir.join("not.msi"), b"not a package").unwrap();
        assert_eq!(package_version(&dir.join("not.msi")), None);
        // Whatever is installed here reads as a version or nothing, never junk.
        if let Some(v) = installed_version() {
            assert!(crate::update::version(&v).is_some(), "{v}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
