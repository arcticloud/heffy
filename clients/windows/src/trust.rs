//! Who may change a program Heffy runs (S3): the port of
//! `only_trusted_can_write` in `src/heffy/_win32.py`.
//!
//! A file or folder is trusted when it is owned by this user or by an
//! account that can already act as the system (SYSTEM, Administrators,
//! TrustedInstaller), and its DACL grants write, delete or permission
//! changes to nobody else. Anything the check cannot read or does not
//! understand (no such path, a NULL DACL, an object ACE, a SID it cannot
//! name) is not trusted.
//!
//! [`decide`] is the rule, OS-neutral and tested anywhere;
//! [`only_trusted_can_write`] reads the owner and DACL on Windows (always
//! false elsewhere).

use std::path::Path;

/// LocalSystem, BUILTIN\Administrators and TrustedInstaller.
pub const SYSTEM_SIDS: [&str; 3] = [
    "S-1-5-18",
    "S-1-5-32-544",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
];
/// An ACE for the checked owner, never an owner identity itself.
const OWNER_RIGHTS: &str = "S-1-3-4";

/// Rights that let a holder change the file or folder, or what it holds:
/// write or append data (add a file or a folder), write extended attributes
/// or attributes, delete a child, delete, change the permissions or the
/// owner, generic write and generic all.
pub const WRITE_RIGHTS: u32 = 0x2 | 0x4 | 0x10 | 0x40 | 0x100 | 0x10000 | 0x40000 | 0x80000 | 0x1000_0000 | 0x4000_0000;
/// CREATOR OWNER: in an inherit-only entry it stands for whoever creates a
/// file or folder inside, who could already write there.
const CREATOR_OWNER: &str = "S-1-3-0";
const INHERIT_ONLY_ACE: u8 = 0x08;
const ACCESS_ALLOWED_ACE: u8 = 0x00;
const ACCESS_ALLOWED_CALLBACK_ACE: u8 = 0x09;
/// Access denied, object, callback, callback object: they take rights away.
const DENIED_TYPES: [u8; 4] = [0x01, 0x06, 0x0A, 0x0C];
/// System audit and alarm entries, labels: they grant nothing.
const AUDIT_TYPES: [u8; 11] = [0x02, 0x03, 0x07, 0x08, 0x0D, 0x0E, 0x0F, 0x10, 0x11, 0x12, 0x13];

/// One access control entry as read: its type, flags, access mask and the
/// SID it names (None when it could not be read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ace {
    pub kind: u8,
    pub flags: u8,
    pub mask: u32,
    pub sid: Option<String>,
}

/// The owner and the DACL of one path. `dacl` None is a NULL DACL, which
/// grants everyone everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Security {
    pub owner: Option<String>,
    pub dacl: Option<Vec<Ace>>,
}

/// The rule: owned by `user_sid` or the system, and no entry grants a
/// write right to anyone else.
pub fn decide(sd: &Security, user_sid: &str) -> bool {
    let trusted = |s: &str| !user_sid.is_empty() && s == user_sid || SYSTEM_SIDS.contains(&s);
    if !sd.owner.as_deref().is_some_and(trusted) {
        return false;
    }
    let Some(dacl) = &sd.dacl else {
        return false;
    };
    for a in dacl {
        if DENIED_TYPES.contains(&a.kind) || AUDIT_TYPES.contains(&a.kind) {
            continue; // takes rights away, or grants nothing
        }
        // An inherit-only entry applies to what is inside (N8): it counts
        // like any other, except CREATOR OWNER's.
        if a.flags & INHERIT_ONLY_ACE != 0 && a.sid.as_deref() == Some(CREATOR_OWNER) {
            continue;
        }
        if a.kind != ACCESS_ALLOWED_ACE && a.kind != ACCESS_ALLOWED_CALLBACK_ACE {
            return false; // an object ACE: not expected on files, so not trusted
        }
        if a.mask & WRITE_RIGHTS != 0 && !a.sid.as_deref().is_some_and(|s| s == OWNER_RIGHTS || trusted(s)) {
            return false;
        }
    }
    true
}

/// Whether only this user and the system can change `path` ([`decide`] on
/// its real owner and DACL). False when it cannot tell, and off Windows.
pub fn only_trusted_can_write(path: &Path) -> bool {
    #[cfg(windows)]
    {
        win::open(path, true).is_some()
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// [`only_trusted_can_write`], keeping the checked object open: the handle
/// reads the data and lets others read too, but nobody may write, rename or
/// delete it while it is held (no write or delete sharing), and a reparse
/// point (a link or junction) is refused. None when it cannot tell, and off
/// Windows. Built-in updates hold their folder and installer this way from
/// the hash check until `msiexec` has started.
pub fn hold_trusted(path: &Path) -> Option<std::fs::File> {
    #[cfg(windows)]
    {
        win::open(path, true)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// [`decide`] on an object already open with READ_CONTROL, read through the
/// handle rather than the name. False when it cannot tell, and off Windows.
pub fn handle_trusted(file: &std::fs::File) -> bool {
    #[cfg(windows)]
    {
        win::security(file)
            .zip(current_user_sid())
            .is_some_and(|(sd, me)| decide(&sd, &me))
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        false
    }
}

/// This process's user SID (`S-1-5-21-...`), for a DACL that names it.
pub fn current_user_sid() -> Option<String> {
    #[cfg(windows)]
    {
        win::current_user_sid()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Read the owner and DACL on an open Windows file with READ_CONTROL.
#[cfg(windows)]
pub fn file_security(file: &std::fs::File) -> Option<(Security, bool)> {
    win::security_with_protection(file)
}

/// Read the user SID of a token opened with TOKEN_QUERY.
#[cfg(windows)]
pub fn token_user_sid(token: std::os::windows::io::BorrowedHandle<'_>) -> Option<String> {
    use std::os::windows::io::AsRawHandle;
    win::token_user_sid(token.as_raw_handle())
}

/// Only absolute drive paths without parent traversal. Skip UNC entries
/// before testing whether a PATH candidate exists.
#[cfg(windows)]
pub fn local_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    let mut parts = path.components();
    matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        && parts.next() == Some(Component::RootDir)
        && parts.all(|p| matches!(p, Component::Normal(_)))
}

/// The same Windows drive-path rule on hosts that are not Windows, for the
/// shared updater logic and its tests: `X:\` or `X:/` followed by plain names,
/// never a relative path, a UNC path or a `..` segment.
#[cfg(not(windows))]
pub fn local_path(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    let bytes = text.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || !matches!(bytes[2], b'\\' | b'/') {
        return false;
    }
    text[3..]
        .split(['\\', '/'])
        .filter(|part| !part.is_empty())
        .all(|part| part != "." && part != "..")
}

/// Keep the checked objects open through process creation. Walk from the
/// drive towards the file without following reparse points. The install
/// root (or PATH folder) and everything below it must pass the ACL rule.
/// Higher directories such as Users need only stay in place.
#[cfg(windows)]
pub fn pin_program(program: &Path, bundled: bool) -> Result<Vec<std::fs::File>, String> {
    let refuse = |p: &Path| format!("Could not verify and hold {} for launch. Reinstall Heffy.", p.display());
    if !local_path(program) {
        return Err(refuse(program));
    }
    let paths: Vec<_> = program.ancestors().collect();
    let last_checked = if bundled { 3 } else { 1 };
    if paths.len() <= last_checked + 1 {
        return Err(refuse(program));
    }
    let mut held = Vec::new();
    for (i, path) in paths.iter().enumerate().rev().skip(1) {
        let file = win::open(path, i <= last_checked).ok_or_else(|| refuse(path))?;
        if file.metadata().map_or(true, |m| m.is_dir() != (i > 0)) {
            return Err(refuse(path));
        }
        held.push(file);
    }
    if bundled {
        let folder = paths[1];
        for path in crate::brain::python_code(folder).map_err(|_| refuse(folder))? {
            if path != program {
                held.push(win::open(&path, true).ok_or_else(|| refuse(&path))?);
            }
        }
    }
    Ok(held)
}

#[cfg(windows)]
mod win {
    use super::{Ace, Security};
    use std::ffi::c_void;
    use std::fs::File;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::sync::OnceLock;

    const SE_FILE_OBJECT: i32 = 1;
    const OWNER_SECURITY_INFORMATION: u32 = 0x1;
    const DACL_SECURITY_INFORMATION: u32 = 0x4;
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_USER_CLASS: i32 = 1;

    // Declared here rather than through the `windows` crate (as `brain.rs`
    // does for job objects): plain advapi32 calls, no extra features.
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn GetSecurityInfo(
            handle: *mut c_void,
            object_type: i32,
            info: u32,
            owner: *mut *mut c_void,
            group: *mut *mut c_void,
            dacl: *mut *mut c_void,
            sacl: *mut *mut c_void,
            sd: *mut *mut c_void,
        ) -> u32;
        fn ConvertSidToStringSidW(sid: *mut c_void, out: *mut *mut u16) -> i32;
        fn GetAce(acl: *mut c_void, index: u32, ace: *mut *mut c_void) -> i32;
        fn GetSecurityDescriptorControl(sd: *mut c_void, control: *mut u16, revision: *mut u32) -> i32;
        fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
        fn GetTokenInformation(token: *mut c_void, class: i32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
        fn GetCurrentProcess() -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    /// `S-1-5-...` for a SID pointer, or None.
    unsafe fn sid_string(sid: *mut c_void) -> Option<String> {
        if sid.is_null() {
            return None;
        }
        let mut out: *mut u16 = std::ptr::null_mut();
        // SAFETY: a SID from the system; the string is freed with LocalFree.
        unsafe {
            if ConvertSidToStringSidW(sid, &mut out) == 0 || out.is_null() {
                return None;
            }
            let mut n = 0usize;
            while *out.add(n) != 0 && n < 256 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(out, n));
            LocalFree(out.cast());
            Some(s)
        }
    }

    /// This process's user SID, read once.
    pub(super) fn current_user_sid() -> Option<String> {
        static SID: OnceLock<Option<String>> = OnceLock::new();
        SID.get_or_init(|| {
            // SAFETY: this process's token, queried into a sized buffer and closed.
            unsafe {
                let mut token: *mut c_void = std::ptr::null_mut();
                if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                    return None;
                }
                let user = token_user_sid(token);
                CloseHandle(token);
                user
            }
        })
        .clone()
    }

    pub(super) fn token_user_sid(token: *mut c_void) -> Option<String> {
        let mut buf = [0u64; 64]; // 512 bytes, pointer-aligned
        let mut len = 0u32;
        // SAFETY: TOKEN_USER starts with SID_AND_ATTRIBUTES, whose first
        // field is the SID pointer into the buffer returned by Windows.
        unsafe {
            if GetTokenInformation(token, TOKEN_USER_CLASS, buf.as_mut_ptr().cast(), 512, &mut len) == 0 {
                return None;
            }
            sid_string(*buf.as_ptr().cast::<*mut c_void>())
        }
    }

    pub(super) fn open(path: &Path, check_acl: bool) -> Option<File> {
        use windows::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL,
        };
        let file = File::options()
            // Attribute access alone does not participate in share checks.
            // FILE_READ_DATA on a directory is FILE_LIST_DIRECTORY.
            .access_mode(FILE_READ_DATA.0 | FILE_READ_ATTRIBUTES.0 | if check_acl { READ_CONTROL.0 } else { 0 })
            .share_mode(FILE_SHARE_READ.0 | if check_acl { 0 } else { FILE_SHARE_WRITE.0 })
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
            .ok()?;
        if file.metadata().ok()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return None;
        }
        if check_acl && !super::decide(&security(&file)?, &current_user_sid()?) {
            return None;
        }
        Some(file)
    }

    /// Query the open object without resolving its name again.
    pub(super) fn security(file: &File) -> Option<Security> {
        security_with_protection(file).map(|(security, _)| security)
    }

    pub(super) fn security_with_protection(file: &File) -> Option<(Security, bool)> {
        let (mut owner, mut dacl, mut sd) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: out pointers into the one security descriptor, freed below.
        unsafe {
            let err = GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut sd,
            );
            if err != 0 {
                return None;
            }
            let (mut control, mut revision) = (0, 0);
            let ok = GetSecurityDescriptorControl(sd, &mut control, &mut revision) != 0;
            let out = ok.then(|| (read(owner, dacl), control & 0x1000 != 0)); // SE_DACL_PROTECTED
            LocalFree(sd);
            out
        }
    }

    /// SAFETY: `owner` and `dacl` point into a live security descriptor.
    unsafe fn read(owner: *mut c_void, dacl: *mut c_void) -> Security {
        unsafe {
            let owner = sid_string(owner);
            if dacl.is_null() {
                return Security { owner, dacl: None };
            }
            // ACL header: AclRevision (1), Sbz1 (1), AclSize (2), AceCount (2), Sbz2 (2).
            let count = *(dacl as *const u8).add(4).cast::<u16>();
            let mut aces = Vec::with_capacity(count as usize);
            for i in 0..count as u32 {
                let mut ace: *mut c_void = std::ptr::null_mut();
                if GetAce(dacl, i, &mut ace) == 0 || ace.is_null() {
                    // Unreadable: an allowed entry for nobody known, never trusted.
                    aces.push(Ace {
                        kind: 0,
                        flags: 0,
                        mask: u32::MAX,
                        sid: None,
                    });
                    continue;
                }
                let p = ace as *const u8;
                let kind = *p;
                let flags = *p.add(1);
                let mask = p.add(4).cast::<u32>().read_unaligned();
                // ACCESS_ALLOWED(_CALLBACK)_ACE: header (4), mask (4), then the SID.
                let sid = if kind == 0x00 || kind == 0x09 {
                    sid_string(p.add(8) as *mut c_void)
                } else {
                    None
                };
                aces.push(Ace { kind, flags, mask, sid });
            }
            Security {
                owner,
                dacl: Some(aces),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "S-1-5-21-1-2-3-1001";
    const EVERYONE: &str = "S-1-1-0";
    const USERS: &str = "S-1-5-32-545";

    fn allow(sid: &str, mask: u32) -> Ace {
        Ace {
            kind: 0,
            flags: 0,
            mask,
            sid: Some(sid.into()),
        }
    }

    fn sd(owner: &str, aces: Vec<Ace>) -> Security {
        Security {
            owner: Some(owner.into()),
            dacl: Some(aces),
        }
    }

    #[test]
    fn profile_install_accepts_package_reads_and_rejects_untrusted_writers() {
        let mut entries = vec![allow(ME, 0x1f01ff)];
        for sid in ["S-1-15-2-1", "S-1-15-2-2", "S-1-15-3-1", "S-1-15-2-123-456"] {
            let mut inherited = allow(sid, 0x1200a9);
            inherited.flags = 0x10;
            entries.push(inherited.clone());
            assert!(decide(&sd(ME, entries.clone()), ME));
            inherited.mask |= 0x2;
            assert!(!decide(&sd(ME, vec![inherited]), ME));
        }
        let deny = Ace {
            kind: 1,
            ..allow(USERS, WRITE_RIGHTS)
        };
        assert!(decide(&sd(ME, vec![deny.clone(), allow(USERS, 0x1200a9)]), ME));
        assert!(!decide(&sd(ME, vec![deny, allow(USERS, 2)]), ME));
        assert!(decide(&sd(ME, vec![allow("S-1-3-4", WRITE_RIGHTS)]), ME));
        assert!(!decide(&sd("S-1-3-4", vec![]), ME));
    }

    #[cfg(windows)]
    #[test]
    fn launch_paths_use_absolute_drive_components() {
        for p in [r"bin\python.exe", r"\\server\share\python.exe", r"C:\bin\..\python.exe"] {
            assert!(!local_path(Path::new(p)));
        }
        assert!(local_path(Path::new(
            r"C:\Users\me\AppData\Local\Heffy\brain\python\python.exe"
        )));
        assert!(local_path(Path::new(
            r"\\?\C:\Program Files\Heffy\brain\python\python.exe"
        )));
        let sys = crate::win::system_dirs();
        let _guard = pin_program(&Path::new(&sys.system32).join("cmd.exe"), false).unwrap();
    }

    #[test]
    fn owned_by_us_or_the_system_and_writable_by_nobody_else() {
        const FULL: u32 = 0x1F01FF;
        const READ_RUN: u32 = 0x1200A9;
        let program_files = sd(
            "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
            vec![
                allow("S-1-5-18", FULL),
                allow("S-1-5-32-544", FULL),
                allow(USERS, READ_RUN),
                allow("S-1-15-2-1", READ_RUN),
                // CREATOR OWNER, inherit only: applies to what is created inside.
                Ace {
                    kind: 0,
                    flags: 0x08 | 0x02,
                    mask: 0x1000_0000,
                    sid: Some("S-1-3-0".into()),
                },
            ],
        );
        assert!(decide(&program_files, ME));
        assert!(decide(&sd(ME, vec![allow(ME, FULL), allow("S-1-5-18", FULL)]), ME));
        // Owned by someone else (the other user who made C:\brain).
        assert!(!decide(&sd("S-1-5-21-1-2-3-1002", vec![allow(ME, FULL)]), ME));
        // Anyone else may write, append, write extended attributes or
        // attributes, delete or change permissions (N8: 0x10, 0x100).
        for right in [
            0x2,
            0x4,
            0x10,
            0x40,
            0x100,
            0x10000,
            0x40000,
            0x80000,
            0x1000_0000,
            0x4000_0000,
        ] {
            assert!(!decide(&sd(ME, vec![allow(EVERYONE, right)]), ME), "{right:#x}");
        }
        // N8: an inherit-only entry decides what the tree inside may become:
        // Everyone:(CI)(IO)(M) on brain\python makes Lib writable by everyone.
        // Only CREATOR OWNER's (on Program Files) stands for whoever creates
        // a file there, who could already write.
        let inherit_only = |sid: &str, mask: u32| Ace {
            kind: 0,
            flags: 0x08 | 0x02 | 0x01,
            mask,
            sid: Some(sid.into()),
        };
        const MODIFY: u32 = 0x1301BF;
        assert!(!decide(&sd(ME, vec![inherit_only(EVERYONE, MODIFY)]), ME));
        assert!(!decide(&sd(ME, vec![inherit_only(USERS, 0x1000_0000)]), ME));
        assert!(decide(&sd(ME, vec![inherit_only(USERS, READ_RUN)]), ME));
        assert!(decide(&sd(ME, vec![inherit_only("S-1-3-0", 0x1000_0000)]), ME));
        assert!(decide(&sd(ME, vec![inherit_only("S-1-5-18", 0x1000_0000)]), ME));
        // Authenticated Users "create folders" on a drive root.
        assert!(!decide(&sd("S-1-5-18", vec![allow("S-1-5-11", 0x4)]), ME));
        // A deny entry or an audit entry changes nothing.
        let deny = Ace {
            kind: 0x01,
            flags: 0,
            mask: FULL,
            sid: Some(EVERYONE.into()),
        };
        assert!(decide(&sd(ME, vec![deny, allow(USERS, READ_RUN)]), ME));
        // What cannot be read or is not understood is not trusted.
        assert!(
            !decide(
                &Security {
                    owner: Some(ME.into()),
                    dacl: None
                },
                ME
            ),
            "NULL DACL"
        );
        assert!(!decide(
            &Security {
                owner: None,
                dacl: Some(vec![])
            },
            ME
        ));
        assert!(!decide(
            &sd(
                ME,
                vec![Ace {
                    kind: 0,
                    flags: 0,
                    mask: 0x2,
                    sid: None
                }]
            ),
            ME
        ));
        assert!(
            !decide(
                &sd(
                    ME,
                    vec![Ace {
                        kind: 0x05,
                        flags: 0,
                        mask: 0,
                        sid: None
                    }]
                ),
                ME
            ),
            "object ACE"
        );
        // Without our own SID only the system counts.
        assert!(!decide(&sd(ME, vec![]), ""));
        assert!(decide(&sd("S-1-5-18", vec![]), ""));
    }

    #[cfg(windows)]
    #[test]
    fn windows_folders_are_trusted_and_a_folder_everyone_may_change_is_not() {
        let sys = crate::win::system_dirs();
        assert!(only_trusted_can_write(Path::new(&sys.system32)));
        assert!(only_trusted_can_write(&Path::new(&sys.system32).join("cmd.exe")));
        let icacls = |dir: &Path, args: &[&str]| {
            let ok = std::process::Command::new(Path::new(&sys.system32).join("icacls.exe"))
                .arg(dir)
                .args(args)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap()
                .success();
            assert!(ok, "icacls {args:?}");
        };
        let me = win::current_user_sid().expect("our SID");
        assert!(me.starts_with("S-1-5-"), "{me}");
        let dir = std::env::temp_dir().join(format!("heffy-trust-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Only us and SYSTEM, nothing inherited from %TEMP% (which may grant
        // others, as sandbox accounts do on some machines).
        let mine = format!("*{me}:(OI)(CI)F");
        icacls(
            &dir,
            &["/inheritance:r", "/grant:r", &mine, "*S-1-5-18:(OI)(CI)F", "/Q"],
        );
        assert!(only_trusted_can_write(&dir), "our own private folder");
        assert!(!only_trusted_can_write(&dir.join("missing")));
        let file = dir.join("python.exe");
        std::fs::write(&file, b"").unwrap();
        assert!(only_trusted_can_write(&file));
        let guard = pin_program(&file, false).unwrap();
        assert!(std::fs::OpenOptions::new().write(true).open(&file).is_err());
        drop(guard);
        assert!(std::fs::OpenOptions::new().write(true).open(&file).is_ok());
        let folder = dir.join("brain").join("python");
        std::fs::create_dir_all(folder.join("Lib").join("site-packages")).unwrap();
        let python = folder.join("python.exe");
        let library = folder.join("python313.zip");
        std::fs::write(&python, b"fixture").unwrap();
        std::fs::write(&library, b"fixture").unwrap();
        let guard = pin_program(&python, true).unwrap();
        assert!(std::fs::File::open(&python).is_ok());
        assert!(std::fs::OpenOptions::new().write(true).open(&library).is_err());
        drop(guard);
        // Everyone may modify: our own temporary folder only.
        icacls(&dir, &["/grant", "*S-1-1-0:(OI)(CI)M", "/T", "/Q"]);
        assert!(!only_trusted_can_write(&dir));
        assert!(!only_trusted_can_write(&file), "inherited onto the file");
        assert!(pin_program(&python, true).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
