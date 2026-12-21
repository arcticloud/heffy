//! The updates folder, `%LOCALAPPDATA%\Heffy\updates`, opened so that no
//! link can send Heffy anywhere else.
//!
//! [`Folder::open`] walks from the drive down to `updates`, opening every
//! folder itself (`FILE_FLAG_OPEN_REPARSE_POINT`, so a junction or symbolic
//! link is opened as the link and refused) and keeping each one open
//! without delete sharing: while a [`Folder`] lives, none of those folders
//! can be renamed, deleted or swapped for a link. Only `Heffy` and
//! `updates` are ever created. The permissions of `updates` are read and,
//! when they are not this user, Administrators and SYSTEM only, replaced
//! through the open handle (`SetKernelObjectSecurity`: that one folder, never
//! what is inside, never by name).
//!
//! Inside the held folder every name resolves to the folder itself, so the
//! file operations go by name, each refusing what a link could abuse: a new
//! file is written under a fresh name and moved over the old one (a link
//! there is replaced, never written through), the log is appended only when
//! it is a plain file with one name, reads refuse links, and cleaning never
//! goes into a subfolder.
//!
//! Updates are off entirely while Heffy runs elevated ([`elevated`]): then
//! nothing here is opened at all.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Why the folder was refused.
pub const REFUSED: &str =
    "The updates folder is not a plain private folder of this account, so Heffy does not update from it.";

/// The updates folder, held (see the module notes).
pub struct Folder {
    path: PathBuf,
    /// From the drive down to `updates` itself.
    held: Vec<File>,
    /// A file of ours inside `updates`, held with no sharing for delete or
    /// rename and removed when this closes. While it is there the folder is
    /// never empty, and only an empty folder can be turned into a junction in
    /// place (R1-4).
    _anchor: Option<File>,
}

impl std::fmt::Debug for Folder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Folder").field("path", &self.path).finish()
    }
}

/// `local_dir\updates`.
pub fn path_in(local_dir: &Path) -> PathBuf {
    local_dir.join("updates")
}

/// True when a junction or symbolic link lies on the folder chain down to
/// `local_dir\updates`. [`Folder::open`] refuses such a chain so nothing is
/// written through the link; the result file writer uses this to keep that
/// refusal while still writing beside a missing or unopenable plain folder.
pub fn link_on_chain(local_dir: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        path_in(local_dir).ancestors().any(|p| {
            std::fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
        })
    }
    #[cfg(not(windows))]
    {
        let _ = local_dir;
        false
    }
}

/// At most `cap` bytes of the plain file at `p` (not a link, one name),
/// read through one handle: the byte cap is enforced on that same handle.
/// Used for the update result file beside the held updates folder.
#[cfg(windows)]
pub(crate) fn read_plain_capped(p: &Path, cap: u64) -> Option<Vec<u8>> {
    let f = win::open_plain(p, false).ok()?;
    if f.metadata().ok()?.len() > cap {
        return None;
    }
    let mut out = Vec::new();
    f.take(cap + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= cap).then_some(out)
}

#[cfg(not(windows))]
pub(crate) fn read_plain_capped(_p: &Path, _cap: u64) -> Option<Vec<u8>> {
    None
}

/// A brand-new file at `p` (it fails when the name exists in any form, a
/// link included), for a writer that has already validated the folders on
/// the way with [`Folder::open`]. 026-L5-update-retry: the update result
/// file is written this way, beside the held updates folder.
pub(crate) fn create_new_file(p: &Path) -> std::io::Result<File> {
    #[cfg(windows)]
    return win::create_new(p);
    #[cfg(not(windows))]
    return std::fs::OpenOptions::new().write(true).create_new(true).open(p);
}

impl Folder {
    /// Opens `local_dir\updates` (creating `local_dir` and `updates` when
    /// `create`). `Ok(None)`: it does not exist and `create` is false.
    pub fn open(local_dir: &Path, create: bool) -> Result<Option<Folder>, String> {
        #[cfg(windows)]
        {
            win::open(local_dir, create)
        }
        #[cfg(not(windows))]
        {
            let _ = (local_dir, create);
            Err(REFUSED.into())
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Every held folder from the drive down is still a plain folder and each
    /// one is where the one above it says (asked of the open handles, not of
    /// the names): none was swapped for a link, none opened through one (G5).
    fn still_plain(&self) -> bool {
        #[cfg(windows)]
        {
            win::chain_whole(&self.held)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    fn named(&self, name: &str) -> Result<PathBuf, String> {
        let ok = !name.is_empty()
            && !name.contains(['\\', '/', ':'])
            && name != "."
            && name != ".."
            && Path::new(name).file_name().is_some_and(|f| f == name);
        // Every operation asks the open handle first, not only the name.
        (ok && self.still_plain())
            .then(|| self.path.join(name))
            .ok_or_else(|| REFUSED.to_string())
    }

    /// The names in the folder, links and broken links included.
    pub fn names(&self) -> Vec<String> {
        if !self.still_plain() {
            return Vec::new();
        }
        std::fs::read_dir(&self.path)
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn exists(&self, name: &str) -> bool {
        self.named(name).is_ok_and(|p| std::fs::symlink_metadata(p).is_ok())
    }

    /// The file `name`, opened so nobody can change, rename or delete it
    /// while held, and only when its owner and DACL pass the trust rule
    /// (`trust::hold_trusted`) and it is a plain file.
    pub fn hold(&self, name: &str) -> Result<File, String> {
        let p = self.named(name)?;
        let f = heffy_windows::trust::hold_trusted(&p).ok_or(REFUSED)?;
        if !f.metadata().is_ok_and(|m| m.is_file()) {
            return Err(REFUSED.into());
        }
        Ok(f)
    }

    /// At most `cap` bytes of `name`; None when it is missing, a link, or larger.
    pub fn read(&self, name: &str, cap: u64) -> Option<Vec<u8>> {
        let f = win::open_plain(&self.named(name).ok()?, false).ok()?;
        let mut out = Vec::new();
        f.take(cap + 1).read_to_end(&mut out).ok()?;
        (out.len() as u64 <= cap).then_some(out)
    }

    /// Writes `data` as `name`: a new file under a fresh name, then moved
    /// over whatever `name` was (a link there is replaced, not followed).
    pub fn write(&self, name: &str, data: &[u8]) -> Result<(), String> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let target = self.named(name)?;
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = self.path.join(format!(".w-{}-{n}.tmp", std::process::id()));
        let res = (|| {
            let mut f = win::create_new(&tmp)?;
            f.write_all(data)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp, &target)
        })();
        if res.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        res.map_err(|e| format!("Could not write {name} in the updates folder: {e}"))
    }

    /// A new file `name`; fails when the name exists in any form.
    pub fn create_new(&self, name: &str) -> Result<File, String> {
        win::create_new(&self.named(name)?).map_err(|e| format!("Could not write {name} in the updates folder: {e}"))
    }

    /// Removes the name `name` (a link goes, never what it points to).
    pub fn remove(&self, name: &str) {
        if let Ok(p) = self.named(name) {
            let _ = std::fs::remove_file(p);
        }
    }

    /// One line at the end of `update.log`, only while it is a plain file
    /// with a single name; anything else is removed and the log starts over.
    pub fn log(&self, line: &str) {
        let Ok(p) = self.named(LOG) else { return };
        let mut f = match win::open_plain(&p, true) {
            Ok(f) => f,
            Err(_) => {
                let _ = std::fs::remove_file(&p);
                match win::create_new(&p) {
                    Ok(f) => f,
                    Err(_) => return,
                }
            }
        };
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }

    /// Removes every file but `keep`; folders and links to folders are left
    /// alone and never entered.
    pub fn clean(&self, keep: &[&str]) {
        if !self.still_plain() {
            return;
        }
        let Ok(entries) = std::fs::read_dir(&self.path) else {
            return;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_file = e
                .file_type()
                .is_ok_and(|t| t.is_file() || (t.is_symlink() && !t.is_dir()));
            if !is_file
                || keep.contains(&name.as_str())
                || ALWAYS_KEPT.contains(&name.as_str())
                || name.starts_with(ANCHOR_PREFIX)
            {
                continue;
            }
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// What the held anchor file in the folder is called (then pid and a number).
pub const ANCHOR_PREFIX: &str = ".hold-";
/// The update log.
pub const LOG: &str = "update.log";
/// Kept by every clean: the log and when the last check was.
const ALWAYS_KEPT: [&str; 2] = [LOG, super::LAST_CHECK_FILE];

/// This process runs with an elevated (administrator) token.
pub fn elevated() -> bool {
    #[cfg(windows)]
    {
        crate::home_acl::is_elevated().unwrap_or(true)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
pub(crate) use win::chain_whole;

#[cfg(windows)]
mod win {
    use super::{Folder, REFUSED};
    use std::ffi::c_void;
    use std::fs::File;
    use std::io::ErrorKind;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    const FILE_LIST_DIRECTORY: u32 = 0x0001;
    const FILE_READ_DATA: u32 = 0x0001;
    const FILE_APPEND_DATA: u32 = 0x0004;
    const FILE_READ_ATTRIBUTES: u32 = 0x0080;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const DACL_SECURITY_INFORMATION: u32 = 0x4;
    const SDDL_REVISION_1: u32 = 1;

    #[repr(C)]
    #[derive(Default)]
    struct ByHandleInfo {
        attributes: u32,
        created: [u32; 2],
        accessed: [u32; 2],
        written: [u32; 2],
        volume: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text: *const u16,
            revision: u32,
            sd: *mut *mut c_void,
            len: *mut u32,
        ) -> i32;
        fn SetKernelObjectSecurity(handle: *mut c_void, info: u32, sd: *mut c_void) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
        fn GetFileInformationByHandle(file: *mut c_void, info: *mut ByHandleInfo) -> i32;
        fn GetFinalPathNameByHandleW(file: *mut c_void, out: *mut u16, len: u32, flags: u32) -> u32;
    }

    /// One folder of the chain, opened as itself (a link is opened as the
    /// link), shared for reading and writing (renames and links made inside
    /// need that) but never for delete or rename.
    pub(super) fn open_dir(p: &Path, last: bool) -> std::io::Result<File> {
        let access = FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | if last { READ_CONTROL | WRITE_DAC } else { 0 };
        File::options()
            .access_mode(access)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(p)
    }

    pub(super) fn plain_dir(f: &File) -> bool {
        f.metadata()
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
    }

    /// Where the open handle really is (`\\?\C:\...`), lower-cased.
    fn final_path(f: &File) -> Option<String> {
        let mut buf = vec![0u16; 4096];
        // SAFETY: a live handle and a buffer of the length given.
        let n = unsafe { GetFinalPathNameByHandleW(f.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
        (n > 0 && n < buf.len()).then(|| String::from_utf16_lossy(&buf[..n]).to_lowercase())
    }

    /// Each folder in `held` (the drive first) is a plain folder, and each one
    /// below the first lies directly under the one before it. A folder that
    /// became a junction after it was opened fails the first test; one that
    /// was opened through a junction (its parent was one a moment before)
    /// fails the second, even if the junction is gone again (G5).
    pub(crate) fn chain_whole(held: &[File]) -> bool {
        if held.is_empty() || !held.iter().all(plain_dir) {
            return false;
        }
        let paths: Option<Vec<String>> = held.iter().map(final_path).collect();
        paths.is_some_and(|p| {
            p.windows(2).all(|w| {
                let parent = w[0].trim_end_matches('\\');
                w[1].strip_prefix(parent)
                    .is_some_and(|rest| rest.starts_with('\\') && !rest[1..].contains('\\'))
            })
        })
    }

    pub(super) fn open(local_dir: &Path, create: bool) -> Result<Option<Folder>, String> {
        let path = super::path_in(local_dir);
        if !heffy_windows::trust::local_path(&path) {
            return Err(REFUSED.into());
        }
        let chain: Vec<&Path> = {
            let mut v: Vec<&Path> = path.ancestors().collect();
            v.reverse();
            v
        };
        let mut held = Vec::with_capacity(chain.len());
        for (i, p) in chain.iter().enumerate() {
            let last = i + 1 == chain.len();
            let made_here = *p == path.as_path() || *p == local_dir;
            let f = match open_dir(p, last) {
                Ok(f) => f,
                Err(e) if e.kind() == ErrorKind::NotFound && !create => return Ok(None),
                Err(e) if e.kind() == ErrorKind::NotFound && made_here => {
                    match std::fs::create_dir(p) {
                        Ok(()) => {}
                        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                        Err(e) => return Err(format!("Could not make the updates folder: {e}")),
                    }
                    open_dir(p, last).map_err(|_| REFUSED)?
                }
                Err(_) => return Err(REFUSED.into()),
            };
            if !plain_dir(&f) {
                return Err(REFUSED.into());
            }
            held.push(f);
        }
        // Every folder above `updates` can be turned into a junction in place
        // while it is empty (it is shared for writing), or `updates` opened
        // through one: ask all the handles again, not only the last (G5).
        if !chain_whole(&held) {
            return Err(REFUSED.into());
        }
        let dir = held.last().ok_or(REFUSED)?;
        if !heffy_windows::trust::handle_trusted(dir) {
            protect(dir)?;
            if !heffy_windows::trust::handle_trusted(dir) {
                return Err(REFUSED.into());
            }
        }
        // An empty folder can be turned into a junction by someone with a
        // handle opened for writing, and the sharing above has to allow that
        // for renames inside to work. A held file inside means it is never
        // empty. The check after it catches a swap made before it existed.
        let anchor = anchor(&path)?;
        if !chain_whole(&held) {
            return Err(REFUSED.into());
        }
        Ok(Some(Folder {
            path,
            held,
            _anchor: Some(anchor),
        }))
    }

    /// `updates\.hold-<pid>-<n>`: new, deleted when closed, shared for reading
    /// only, so nobody can delete or rename it while it is held.
    fn anchor(dir: &Path) -> Result<File, String> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("{}{}-{n}", super::ANCHOR_PREFIX, std::process::id());
        File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .access_mode(0x8000_0000 | 0x4000_0000 | 0x0001_0000) // GENERIC_READ | GENERIC_WRITE | DELETE
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | 0x0400_0000 /* DELETE_ON_CLOSE */)
            .open(dir.join(name))
            .map_err(|_| REFUSED.to_string())
    }

    /// This user, Administrators and SYSTEM, full control, inherited by what
    /// is made inside; nothing inherited from above. Set on the open handle.
    fn protect(dir: &File) -> Result<(), String> {
        let user = heffy_windows::trust::current_user_sid().ok_or("Could not read this account's id.")?;
        let sddl = format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)");
        let wide: Vec<u16> = std::ffi::OsStr::new(&sddl).encode_wide().chain(Some(0)).collect();
        let mut sd: *mut c_void = std::ptr::null_mut();
        // SAFETY: a NUL-terminated string; the descriptor is freed with LocalFree.
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err("Could not describe the updates folder's permissions.".into());
            }
            let ok = SetKernelObjectSecurity(dir.as_raw_handle(), DACL_SECURITY_INFORMATION, sd) != 0;
            LocalFree(sd);
            if !ok {
                return Err(format!(
                    "Could not set the updates folder's permissions ({}).",
                    std::io::Error::last_os_error()
                ));
            }
        }
        Ok(())
    }

    /// A file that is not a link, with exactly one name: for reading, or
    /// for appending (`append`).
    pub(super) fn open_plain(p: &Path, append: bool) -> std::io::Result<File> {
        let access = if append {
            FILE_APPEND_DATA | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | SYNCHRONIZE
        } else {
            FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE
        };
        let f = File::options()
            .access_mode(access)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(p)?;
        let mut info = ByHandleInfo::default();
        // SAFETY: a live handle and a struct of the documented layout.
        let ok = unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } != 0;
        if !ok || info.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || info.attributes & 0x10 != 0 || info.links != 1
        {
            return Err(std::io::Error::new(ErrorKind::InvalidData, "not a plain file"));
        }
        Ok(f)
    }

    /// A new file; fails when the name exists in any form, a link included.
    pub(super) fn create_new(p: &Path) -> std::io::Result<File> {
        File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(p)
    }
}

#[cfg(not(windows))]
mod win {
    use std::fs::File;
    use std::path::Path;
    pub(super) fn open_plain(_: &Path, _: bool) -> std::io::Result<File> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    pub(super) fn create_new(_: &Path) -> std::io::Result<File> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("heffy-folder-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn junction(link: &Path, target: &Path) {
        let st = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(st.status.success(), "{st:?}");
    }

    fn acl(p: &Path) -> String {
        let o = std::process::Command::new("icacls").arg(p).output().unwrap();
        String::from_utf8_lossy(&o.stdout).replace(&p.to_string_lossy().to_string(), "")
    }

    #[test]
    fn a_new_folder_is_made_private_and_held() {
        let root = scratch("new");
        let local = root.join("Heffy");
        assert!(
            Folder::open(&local, false).unwrap().is_none(),
            "nothing is made without asking"
        );
        assert!(!local.exists());
        let f = Folder::open(&local, true).unwrap().unwrap();
        assert!(heffy_windows::trust::only_trusted_can_write(f.path()));
        // While held, neither the folder nor anything above it can be renamed.
        assert!(std::fs::rename(&local, root.join("moved")).is_err());
        assert!(std::fs::rename(f.path(), local.join("moved")).is_err());
        drop(f);
        assert!(std::fs::rename(&local, root.join("moved")).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_junction_for_the_updates_folder_is_refused_and_its_target_untouched() {
        let root = scratch("junction");
        let local = root.join("Heffy");
        std::fs::create_dir_all(&local).unwrap();
        // Where an attacker points it: a folder with a file, permissions as they were.
        let target = root.join("target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("heffy.exe"), b"program").unwrap();
        std::process::Command::new("icacls")
            .arg(&target)
            .args(["/grant", "*S-1-5-32-545:(OI)(CI)RX"])
            .output()
            .unwrap();
        let before = (acl(&target), acl(&target.join("heffy.exe")));
        junction(&path_in(&local), &target);
        assert_eq!(Folder::open(&local, true).unwrap_err(), REFUSED);
        assert_eq!(Folder::open(&local, false).unwrap_err(), REFUSED);
        assert_eq!(
            (acl(&target), acl(&target.join("heffy.exe"))),
            before,
            "the target's permissions are unchanged"
        );
        assert_eq!(std::fs::read(target.join("heffy.exe")).unwrap(), b"program");
        let _ = std::fs::remove_dir(path_in(&local));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_junction_higher_up_is_refused_too() {
        let root = scratch("junction-up");
        let real = root.join("real");
        std::fs::create_dir_all(real.join("updates")).unwrap();
        std::fs::write(real.join("updates").join("keep.txt"), b"x").unwrap();
        let local = root.join("Heffy");
        junction(&local, &real);
        assert_eq!(Folder::open(&local, true).unwrap_err(), REFUSED);
        assert!(real.join("updates").join("keep.txt").exists());
        let _ = std::fs::remove_dir(&local);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn writes_replace_links_and_the_log_never_writes_through_one() {
        let root = scratch("links");
        let local = root.join("Heffy");
        let f = Folder::open(&local, true).unwrap().unwrap();
        let outside = root.join("outside.txt");
        std::fs::write(&outside, b"someone else's file").unwrap();
        // A hard link named like a file Heffy writes.
        std::fs::hard_link(&outside, f.path().join(super::super::LAST_CHECK_FILE)).unwrap();
        f.write(super::super::LAST_CHECK_FILE, b"{\"at\":1}").unwrap();
        assert_eq!(std::fs::read(&outside).unwrap(), b"someone else's file");
        assert_eq!(
            std::fs::read(f.path().join(super::super::LAST_CHECK_FILE)).unwrap(),
            b"{\"at\":1}"
        );
        // The log as a hard link: removed and started again.
        std::fs::hard_link(&outside, f.path().join(LOG)).unwrap();
        f.log("installing");
        assert_eq!(std::fs::read(&outside).unwrap(), b"someone else's file");
        assert_eq!(std::fs::read(f.path().join(LOG)).unwrap(), b"installing\n");
        f.log("done");
        assert_eq!(std::fs::read(f.path().join(LOG)).unwrap(), b"installing\ndone\n");
        // Reads refuse a file with a second name.
        std::fs::hard_link(&outside, f.path().join("x.json")).unwrap();
        assert_eq!(f.read("x.json", 100), None);
        assert_eq!(
            f.read(super::super::LAST_CHECK_FILE, 100).as_deref(),
            Some(&b"{\"at\":1}"[..])
        );
        assert_eq!(f.read(super::super::LAST_CHECK_FILE, 3), None, "larger than asked");
        // Names that leave the folder are refused.
        for bad in ["..", r"..\x", "a/b", "C:x", ""] {
            assert!(f.write(bad, b"x").is_err(), "{bad}");
        }
        // Cleaning removes files and links, never what is behind a folder link.
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("precious"), b"p").unwrap();
        junction(&f.path().join("j"), &elsewhere);
        std::fs::write(f.path().join("old.msi"), b"o").unwrap();
        f.clean(&[]);
        assert!(!f.path().join("old.msi").exists() && !f.path().join("x.json").exists());
        assert!(elsewhere.join("precious").exists());
        assert!(f.path().join(LOG).exists() && f.path().join(super::super::LAST_CHECK_FILE).exists());
        drop(f);
        let _ = std::fs::remove_dir(root.join("Heffy").join("updates").join("j"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_others_can_write_is_made_private_again() {
        let root = scratch("open");
        let local = root.join("Heffy");
        std::fs::create_dir_all(path_in(&local)).unwrap();
        std::process::Command::new("icacls")
            .arg(path_in(&local))
            .args(["/grant", "*S-1-1-0:(OI)(CI)M"])
            .output()
            .unwrap();
        assert!(!heffy_windows::trust::only_trusted_can_write(&path_in(&local)));
        let f = Folder::open(&local, true).unwrap().unwrap();
        assert!(heffy_windows::trust::only_trusted_can_write(f.path()));
        drop(f);
        let _ = std::fs::remove_dir_all(&root);
    }
    /// Turns the existing empty folder `dir` into a junction to `target`
    /// (FSCTL_SET_REPARSE_POINT on a handle opened with `access`), the way
    /// someone else running as this user would after Heffy checked it.
    fn junction_in_place(dir: &Path, target: &Path, access: u32) -> std::io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn DeviceIoControl(
                h: *mut std::ffi::c_void,
                code: u32,
                inp: *const std::ffi::c_void,
                inlen: u32,
                out: *mut std::ffi::c_void,
                outlen: u32,
                ret: *mut u32,
                ov: *mut std::ffi::c_void,
            ) -> i32;
        }
        let f = File::options()
            .access_mode(access)
            .share_mode(7)
            .custom_flags(0x0200_0000 | 0x0020_0000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
            .open(dir)?;
        let subst: Vec<u16> = std::ffi::OsStr::new(&format!(r"\??\{}", target.display()))
            .encode_wide()
            .collect();
        let sb = (subst.len() * 2) as u16;
        let mut buf = Vec::new();
        buf.extend(0xA000_0003u32.to_le_bytes());
        buf.extend((8 + sb + 2 + 2).to_le_bytes());
        buf.extend(0u16.to_le_bytes());
        for v in [0u16, sb, sb + 2, 0] {
            buf.extend(v.to_le_bytes());
        }
        for c in subst {
            buf.extend(c.to_le_bytes());
        }
        buf.extend([0u8; 4]);
        let mut ret = 0u32;
        // SAFETY: a live handle and a buffer of the documented layout.
        let ok = unsafe {
            DeviceIoControl(
                f.as_raw_handle(),
                0x0009_00A4,
                buf.as_ptr().cast(),
                buf.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut ret,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    #[test]
    fn r1_4_an_empty_updates_folder_cannot_become_a_junction_while_held() {
        let root = scratch("inplace");
        let local = root.join("Heffy");
        let f = Folder::open(&local, true).unwrap().unwrap();
        let target = root.join("target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("precious"), b"p").unwrap();
        // GENERIC_WRITE, FILE_WRITE_DATA, FILE_WRITE_ATTRIBUTES, and both.
        for access in [0x4000_0000u32, 0x2, 0x100, 0x102] {
            let _ = junction_in_place(f.path(), &target, access);
            let m = std::fs::symlink_metadata(f.path()).unwrap();
            assert!(
                m.is_dir()
                    && !m.file_type().is_symlink()
                    && std::os::windows::fs::MetadataExt::file_attributes(&m) & 0x400 == 0,
                "access {access:#x} turned the held folder into a link"
            );
        }
        // And cleaning goes nowhere near the target.
        f.clean(&[]);
        assert!(target.join("precious").exists());
        drop(f);
        // The helper itself works on a folder nobody holds (so the checks above mean something).
        let loose = root.join("loose");
        std::fs::create_dir_all(&loose).unwrap();
        junction_in_place(&loose, &target, 0x4000_0000).unwrap();
        assert!(std::fs::symlink_metadata(&loose).unwrap().file_type().is_symlink());
        let _ = std::fs::remove_dir(&loose);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn g5_a_folder_opened_through_a_junction_is_not_a_whole_chain() {
        let root = scratch("g5");
        let local = root.join("Heffy");
        let f = Folder::open(&local, true).unwrap().unwrap();
        assert!(win::chain_whole(&f.held), "an ordinary chain is whole");
        drop(f);
        // An empty Heffy turns into a junction to `target` after it was
        // opened, and `updates` is then opened by its path, through it.
        let (heffy, target) = (root.join("heffy2"), root.join("target"));
        std::fs::create_dir_all(&heffy).unwrap();
        std::fs::create_dir_all(path_in(&target)).unwrap();
        let held = [
            win::open_dir(&root, false).unwrap(),
            win::open_dir(&heffy, false).unwrap(),
        ];
        assert!(win::chain_whole(&held));
        junction_in_place(&heffy, &target, 0x4000_0000).unwrap();
        assert!(!win::chain_whole(&held), "Heffy itself became a link");
        // `updates` opened by its path now lands in the target: not under Heffy.
        let through = win::open_dir(&path_in(&heffy), true).unwrap();
        let [root_h, heffy_h] = held;
        assert!(!win::chain_whole(&[root_h, heffy_h, through]));
        let _ = std::fs::remove_dir_all(&root);
    }
}
