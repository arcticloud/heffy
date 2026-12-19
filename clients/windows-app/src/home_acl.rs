//! Repair the protected home directory left by an elevated Python mkdir(0700).
//! The elevated mode takes no path or SID from the caller. It uses the
//! desktop user's token and changes only the existing .heffy directory.

// The flag exists on every platform so the start decision (`main.rs`)
// compiles everywhere; only the Windows helper acts on it.
pub const REPAIR_FLAG: &str = "--repair-home-access";

/// The message a person sees when Heffy could not leave administrator rights.
pub const ADMIN_MESSAGE: &str =
    "Heffy is running as administrator. Open Heffy from the Start menu with your usual permissions.";

#[cfg(windows)]
pub use win::{is_elevated, relaunch_unelevated, repair, request_repair};

#[cfg(not(windows))]
pub fn relaunch_unelevated() -> Result<(), String> {
    Err("Heffy can restart without administrator rights on Windows only.".into())
}

#[cfg(not(windows))]
pub fn repair() -> Result<(), String> {
    Err("Heffy can repair its folder permissions on Windows only.".into())
}

#[cfg(not(windows))]
pub fn request_repair() -> Result<(), String> {
    Err("Heffy can repair its folder permissions on Windows only.".into())
}

#[cfg(windows)]
mod win {
    use std::ffi::{OsString, c_void};
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::{Path, PathBuf};

    use heffy_windows::trust::{self, SYSTEM_SIDS, Security};
    use windows::Win32::Foundation::{CloseHandle, ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, LUID, WAIT_OBJECT_0};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, DuplicateTokenEx, GetTokenInformation, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
        SE_PRIVILEGE_ENABLED, SecurityImpersonation, TOKEN_ACCESS_MASK, TOKEN_ADJUST_PRIVILEGES, TOKEN_DUPLICATE,
        TOKEN_ELEVATION, TOKEN_PRIVILEGES, TOKEN_QUERY, TokenElevation, TokenPrimary,
    };
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL,
    };
    use windows::Win32::System::Threading::{
        CREATE_NO_WINDOW, CreateProcessWithTokenW, GetCurrentProcess, GetExitCodeProcess, LOGON_WITH_PROFILE,
        OpenProcess, OpenProcessToken, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
        WaitForSingleObject,
    };
    use windows::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId, SW_HIDE};
    use windows::core::{HSTRING, PCWSTR, PWSTR, w};

    const REFUSED: &str = "Heffy could not verify that it was safe to change its data folder permissions.";
    const FULL_ACCESS: u32 = 0x1f01ff;

    #[link(name = "userenv")]
    unsafe extern "system" {
        fn GetUserProfileDirectoryW(token: HANDLE, path: *mut u16, size: *mut u32) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            string: PCWSTR,
            revision: u32,
            sd: *mut *mut c_void,
            size: *mut u32,
        ) -> i32;
        fn GetSecurityDescriptorOwner(sd: *mut c_void, owner: *mut *mut c_void, defaulted: *mut i32) -> i32;
        fn GetSecurityDescriptorDacl(
            sd: *mut c_void,
            present: *mut i32,
            dacl: *mut *mut c_void,
            defaulted: *mut i32,
        ) -> i32;
        fn SetSecurityInfo(
            handle: *mut c_void,
            object: i32,
            info: u32,
            owner: *mut c_void,
            group: *mut c_void,
            dacl: *mut c_void,
            sacl: *mut c_void,
        ) -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }

    fn token_with(process: HANDLE, access: TOKEN_ACCESS_MASK) -> windows::core::Result<OwnedHandle> {
        let mut token = HANDLE::default();
        // SAFETY: OpenProcessToken returns an owned handle on success.
        unsafe {
            OpenProcessToken(process, access, &mut token)?;
            Ok(OwnedHandle::from_raw_handle(token.0))
        }
    }

    fn token(process: HANDLE) -> windows::core::Result<OwnedHandle> {
        token_with(process, TOKEN_QUERY)
    }

    pub fn is_elevated() -> windows::core::Result<bool> {
        let token = token(unsafe { GetCurrentProcess() })?;
        let mut value = TOKEN_ELEVATION::default();
        let mut size = 0;
        // SAFETY: the token is live and the buffer is sized for TokenElevation.
        unsafe {
            GetTokenInformation(
                HANDLE(token.as_raw_handle()),
                TokenElevation,
                Some((&mut value as *mut TOKEN_ELEVATION).cast()),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut size,
            )?;
        }
        Ok(value.TokenIsElevated != 0)
    }

    /// One argument as Windows parses it in a command line (quoted when it
    /// has a space, tab or quote; backslashes before a quote are doubled),
    /// in UTF-16: what the file system names is kept exactly, no lossy
    /// UTF-8 step in between.
    fn quote_arg(arg: &std::ffi::OsStr) -> Vec<u16> {
        let s: Vec<u16> = arg.encode_wide().collect();
        if !s.is_empty() && !s.iter().copied().any(|c| matches!(c, 0x20 | 0x09 | 0x22)) {
            return s;
        }
        let mut out = vec![0x22];
        let mut slashes = 0usize;
        for &c in &s {
            match c {
                0x5C => slashes += 1,
                0x22 => {
                    out.extend(std::iter::repeat(0x5Cu16).take(slashes * 2 + 1));
                    out.push(0x22);
                    slashes = 0;
                }
                _ => {
                    out.extend(std::iter::repeat(0x5Cu16).take(slashes));
                    slashes = 0;
                    out.push(c);
                }
            }
        }
        out.extend(std::iter::repeat(0x5Cu16).take(slashes * 2));
        out.push(0x22);
        out
    }

    /// Starts this program again with the desktop user's own (unelevated)
    /// token, duplicated from explorer.exe, and returns once it started.
    /// The elevated copy then exits without showing anything. A desktop that
    /// itself runs elevated is refused (no unelevated token exists).
    pub fn relaunch_unelevated() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| format!("Heffy could not find its own program. {e}"))?;
        let mut cmdline = quote_arg(exe.as_os_str());
        for arg in std::env::args_os().skip(1) {
            cmdline.push(0x20);
            cmdline.extend(quote_arg(&arg));
        }
        cmdline.push(0);
        // The exact path, as `lpApplicationName`, so the program the copy
        // starts is this file and nothing shorter than `MAX_PATH` of the
        // command line. The file system's name survives (surrogates too).
        let mut program: Vec<u16> = exe.as_os_str().encode_wide().collect();
        program.push(0);

        // SAFETY: the desktop window belongs to explorer.exe in this session.
        let desktop = unsafe { GetShellWindow() };
        let mut pid = 0u32;
        // SAFETY: desktop is checked and pid is a valid out pointer.
        if desktop.0.is_null() || unsafe { GetWindowThreadProcessId(desktop, Some(&mut pid)) } == 0 || pid == 0 {
            return Err("Heffy could not find the desktop to restart with your usual permissions.".into());
        }
        // SAFETY: OpenProcess returns an owned handle on success.
        let process = unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                .map_err(|e| format!("Heffy could not reach the desktop process. {e}"))?;
            OwnedHandle::from_raw_handle(h.0)
        };
        let shell_token = token_with(HANDLE(process.as_raw_handle()), TOKEN_QUERY | TOKEN_DUPLICATE)
            .map_err(|e| format!("Heffy could not read the desktop user's token. {e}"))?;
        let mut primary = HANDLE::default();
        // SAFETY: the token handle is live and primary receives an owned handle on success.
        unsafe {
            DuplicateTokenEx(
                HANDLE(shell_token.as_raw_handle()),
                TOKEN_ACCESS_MASK(0x0200_0000), // MAXIMUM_ALLOWED
                None,
                SecurityImpersonation,
                TokenPrimary,
                &mut primary,
            )
        }
        .map_err(|e| format!("Heffy could not copy the desktop user's token. {e}"))?;
        // SAFETY: DuplicateTokenEx returned an owned primary token.
        let primary = unsafe { OwnedHandle::from_raw_handle(primary.0) };
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        // SAFETY: the token is live and the buffer is sized for TokenElevation.
        unsafe {
            GetTokenInformation(
                HANDLE(primary.as_raw_handle()),
                TokenElevation,
                Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut size,
            )
        }
        .map_err(|e| format!("Heffy could not check the desktop user's permissions. {e}"))?;
        if elevation.TokenIsElevated != 0 {
            return Err("The desktop itself runs with administrator rights.".into());
        }
        let si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        // SAFETY: the token and command line are live for the call; the new
        // process gets the desktop user's own environment and profile.
        unsafe {
            CreateProcessWithTokenW(
                HANDLE(primary.as_raw_handle()),
                LOGON_WITH_PROFILE,
                PCWSTR(program.as_ptr()),
                Some(PWSTR(cmdline.as_mut_ptr())),
                CREATE_NO_WINDOW,
                None,
                PCWSTR::null(),
                &si,
                &mut pi,
            )
        }
        .map_err(|e| format!("Heffy could not start again with your usual permissions. {e}"))?;
        // SAFETY: both handles were returned by CreateProcessWithTokenW.
        unsafe {
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
        Ok(())
    }

    /// Resolve the profile through Windows, including when UAC used another
    /// account's credentials. USERPROFILE from the environment is not trusted.
    fn desktop_profile() -> Result<(String, PathBuf), String> {
        // SAFETY: Win32 writes the shell's PID to an initialized u32.
        let desktop = unsafe { GetShellWindow() };
        let mut pid = 0;
        if desktop.0.is_null() || unsafe { GetWindowThreadProcessId(desktop, Some(&mut pid)) } == 0 {
            return Err(REFUSED.into());
        }
        // SAFETY: OpenProcess returns an owned handle on success.
        let process = unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(|_| REFUSED)?;
            OwnedHandle::from_raw_handle(h.0)
        };
        let token = token(HANDLE(process.as_raw_handle())).map_err(|_| REFUSED)?;
        let user = trust::token_user_sid(token.as_handle()).ok_or(REFUSED)?;
        let handle = HANDLE(token.as_raw_handle());
        let mut size = 0;
        // SAFETY: Windows sizes the buffer, then writes at most that many UTF-16 units.
        unsafe { GetUserProfileDirectoryW(handle, std::ptr::null_mut(), &mut size) };
        if size == 0 || size > 32_768 {
            return Err(REFUSED.into());
        }
        let mut path = vec![0; size as usize];
        if unsafe { GetUserProfileDirectoryW(handle, path.as_mut_ptr(), &mut size) } == 0 {
            return Err(REFUSED.into());
        }
        let end = path.iter().position(|&c| c == 0).ok_or(REFUSED)?;
        Ok((user, PathBuf::from(OsString::from_wide(&path[..end]))))
    }

    pub fn request_repair() -> Result<(), String> {
        let (user, profile) = desktop_profile()?;
        if trust::current_user_sid().as_deref() != Some(&user)
            || std::env::var_os("USERPROFILE").map(PathBuf::from).as_ref() != Some(&profile)
        {
            return Err(REFUSED.into());
        }
        let exe = std::env::current_exe().map_err(|_| REFUSED)?;
        let held = trust::pin_program(&exe, false)?;
        let exe = HSTRING::from(exe.as_os_str());
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
            lpFile: PCWSTR(exe.as_ptr()),
            lpVerb: w!("runas"),
            lpParameters: w!("--repair-home-access"),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        // SAFETY: both strings outlive the call and hProcess is owned on success.
        let child = unsafe {
            ShellExecuteExW(&mut info).map_err(|e| {
                if e.code().0 as u32 == 0x8007_04c7 {
                    // ERROR_CANCELLED
                    "Windows did not approve the repair. You can try again when you are ready.".into()
                } else {
                    format!("Windows could not start the repair. {e}")
                }
            })?;
            if info.hProcess.is_invalid() {
                return Err(REFUSED.into());
            }
            OwnedHandle::from_raw_handle(info.hProcess.0)
        };
        drop(held);
        let mut code = 1;
        let child = HANDLE(child.as_raw_handle());
        // SAFETY: the process handle stays live until its result is read.
        if unsafe { WaitForSingleObject(child, 60_000) } == WAIT_OBJECT_0
            && unsafe { GetExitCodeProcess(child, &mut code) }.is_ok()
            && code == 0
        {
            Ok(())
        } else {
            Err("Heffy could not restore the folder permissions. Windows may have changed the folder or its security settings.".into())
        }
    }

    fn is_directory(file: &File) -> bool {
        file.metadata()
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
    }

    fn open_directory(path: &Path, access: u32) -> io::Result<File> {
        let file = OpenOptions::new()
            .access_mode(access)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)?;
        if !is_directory(&file) {
            return Err(io::Error::other(REFUSED));
        }
        Ok(file)
    }

    fn legacy_acl(sd: &Security, protected: bool) -> bool {
        let legacy_sids = [SYSTEM_SIDS[0], SYSTEM_SIDS[1], "S-1-3-4"];
        protected
            && sd.owner.as_deref() == Some(SYSTEM_SIDS[1])
            && sd.dacl.as_ref().is_some_and(|aces| {
                aces.len() == legacy_sids.len()
                    && legacy_sids.iter().all(|sid| {
                        aces.iter().any(|ace| {
                            ace.kind == 0
                                && ace.flags == 0x03
                                && ace.mask == FULL_ACCESS
                                && ace.sid.as_deref() == Some(*sid)
                        })
                    })
            })
    }

    fn repairable_acl(sd: &Security, protected: bool, user: &str) -> bool {
        // The old elevated-mkdir folder has the exact protected Administrators
        // ACL. A folder made by hand or by an older layout may instead be
        // owned by this user (or SYSTEM/Administrators) with a broader,
        // inherited ACL; repairing is safe once the profile and whole path
        // are checked, so accept those too.
        legacy_acl(sd, protected)
            || sd
                .owner
                .as_deref()
                .is_some_and(|owner| owner == user || SYSTEM_SIDS.contains(&owner))
    }

    /// Rights that let a holder read the folder, its children or its
    /// permissions. A Windows profile also carries capability SIDs (for
    /// packaged apps) with only traverse and synchronize rights; those grant
    /// neither read nor write.
    const READ_RIGHTS: u32 = 0x1 | 0x8 | 0x20_000 | 0x8000_0000 | 0x1000_0000;

    fn private_profile(sd: &Security, user: &str) -> bool {
        // The control endpoint contains a secret, so inherited read access
        // matters too. A profile with an unfamiliar ACL needs manual review.
        trust::decide(sd, user)
            && sd.dacl.as_ref().is_some_and(|aces| {
                aces.iter().all(|ace| {
                    if ace.mask & (READ_RIGHTS | trust::WRITE_RIGHTS) == 0 {
                        return true; // traverse/synchronize only, grants no data access
                    }
                    ace.kind == 0
                        && ace.sid.as_deref().is_some_and(|sid| {
                            sid == user
                        || sid == "S-1-3-4" // OWNER RIGHTS, the owner is this user
                        || SYSTEM_SIDS.contains(&sid)
                        || (sid == "S-1-3-0" && ace.flags & 0x08 != 0)
                        })
                })
            })
    }

    pub fn repair() -> Result<(), String> {
        if !is_elevated().map_err(|_| REFUSED)? {
            return Err(REFUSED.into());
        }
        let (user, profile) = desktop_profile()?;
        let mut held = Vec::new();
        let home = profile.join(".heffy");
        if !trust::local_path(&home) {
            return Err(REFUSED.into());
        }
        let ancestors: Vec<_> = profile.ancestors().collect();
        for path in ancestors.into_iter().rev() {
            held.push(open_directory(path, READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0).map_err(|_| REFUSED)?);
        }
        let parent = held.last().and_then(trust::file_security).ok_or(REFUSED)?.0;
        if !private_profile(&parent, &user) {
            return Err(REFUSED.into());
        }
        // MAXIMUM_ALLOWED tells SetSecurityInfo to change only this handle's
        // ACL. Inheritance is enabled here without walking any child paths.
        held.push(open_directory(&home, 0x0200_0000).map_err(|_| REFUSED)?);
        let dir = held.last().ok_or(REFUSED)?;
        let (security, protected) = trust::file_security(dir).ok_or(REFUSED)?;
        if !crate::update::folder::chain_whole(&held) || !repairable_acl(&security, protected, &user) {
            return Err(REFUSED.into());
        }
        if trust::current_user_sid().as_deref() != Some(&user) {
            enable_restore_privilege().map_err(|e| format!("Windows could not authorize restoring the owner. {e}"))?;
        }
        restore_access(dir, &user)
            .map_err(|e| format!("Heffy could not restore the permissions on {}. {e}", home.display()))
    }

    /// UAC may use a different administrator. Assigning an owner outside
    /// that token requires SeRestorePrivilege. Only the one-shot helper
    /// enables it, after validating and holding its target.
    fn enable_restore_privilege() -> windows::core::Result<()> {
        let mut token = HANDLE::default();
        let mut luid = LUID::default();
        // SAFETY: token is owned on success. The privilege list contains one
        // entry, and its buffer stays live for AdjustTokenPrivileges.
        unsafe {
            OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token)?;
            let owned = OwnedHandle::from_raw_handle(token.0);
            LookupPrivilegeValueW(PCWSTR::null(), w!("SeRestorePrivilege"), &mut luid)?;
            let privileges = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            AdjustTokenPrivileges(HANDLE(owned.as_raw_handle()), false, Some(&privileges), 0, None, None)?;
            if GetLastError() == ERROR_NOT_ALL_ASSIGNED {
                return Err(ERROR_NOT_ALL_ASSIGNED.into());
            }
            Ok(())
        }
    }

    fn restore_access(dir: &File, user: &str) -> io::Result<()> {
        let sddl = HSTRING::from(format!(
            "O:{user}D:(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
        ));
        // SAFETY: Windows allocates the descriptor and owns the lifetime of
        // its nested pointers until LocalFree. The directory handle stays live.
        unsafe {
            let mut sd = std::ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                1,
                &mut sd,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let mut owner = std::ptr::null_mut();
            let mut dacl = std::ptr::null_mut();
            let (mut present, mut defaulted) = (0, 0);
            let result = if GetSecurityDescriptorOwner(sd, &mut owner, &mut defaulted) == 0
                || GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) == 0
            {
                Err(io::Error::last_os_error())
            } else if owner.is_null() || present == 0 || dacl.is_null() {
                Err(io::Error::other(REFUSED))
            } else {
                // SE_FILE_OBJECT, OWNER | DACL | UNPROTECTED_DACL_SECURITY_INFORMATION.
                match SetSecurityInfo(
                    dir.as_raw_handle(),
                    1,
                    0x2000_0005,
                    owner,
                    std::ptr::null_mut(),
                    dacl,
                    std::ptr::null_mut(),
                ) {
                    0 => Ok(()),
                    error => Err(io::Error::from_raw_os_error(error as i32)),
                }
            };
            LocalFree(sd);
            result
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use heffy_windows::trust::Ace;

        #[test]
        fn a_command_line_argument_is_quoted_the_way_windows_parses_it() {
            use std::ffi::{OsStr, OsString};
            let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
            assert_eq!(quote_arg(OsStr::new("--fake")), u("--fake"));
            assert_eq!(
                quote_arg(OsStr::new(r"C:\Program Files\Heffy\bin\heffy.exe")),
                u(r#""C:\Program Files\Heffy\bin\heffy.exe""#)
            );
            assert_eq!(quote_arg(OsStr::new(r"C:\Heffy\")), u(r"C:\Heffy\"));
            assert_eq!(quote_arg(OsStr::new(r"C:\Heffy dir\")), u(r#""C:\Heffy dir\\""#));
            assert_eq!(quote_arg(OsStr::new(r#"a "b" c"#)), u(r#""a \"b\" c""#));
            assert_eq!(quote_arg(OsStr::new("")), u(r#""""#));
            // UTF-16 all the way: a name with a lone surrogate (a file name
            // the file system may hold) is not made unreadable by a lossy
            // UTF-8 step.
            let lone = OsString::from_wide(&[0x61, 0xD83D]);
            assert_eq!(quote_arg(&lone), vec![0x61, 0xD83D]);
        }

        #[test]
        fn recognizes_only_the_protected_python_acl_owned_by_administrators() {
            let acl = [SYSTEM_SIDS[0], SYSTEM_SIDS[1], "S-1-3-4"].map(|sid| Ace {
                kind: 0,
                flags: 3,
                mask: FULL_ACCESS,
                sid: Some(sid.into()),
            });
            let mut sd = Security {
                owner: Some(SYSTEM_SIDS[1].into()),
                dacl: Some(acl.to_vec()),
            };
            assert!(legacy_acl(&sd, true));
            assert!(!legacy_acl(&sd, false));
            sd.owner = Some("S-1-5-21-123".into());
            assert!(!legacy_acl(&sd, true));
            assert!(
                private_profile(&sd, "S-1-5-21-123"),
                "OWNER RIGHTS now names that owner"
            );
            assert!(!private_profile(&sd, "S-1-5-21-999"), "another user owns the profile");
            // A pre-existing broad folder owned by the user (or by
            // Administrators) is repairable, but not one owned by a stranger.
            assert!(repairable_acl(&sd, false, "S-1-5-21-123"));
            assert!(!repairable_acl(&sd, false, "S-1-5-21-999"));
            let admin_owned = Security {
                owner: Some(SYSTEM_SIDS[1].into()),
                dacl: Some(acl.to_vec()),
            };
            assert!(repairable_acl(&admin_owned, false, "S-1-5-21-123"));
            let stranger = Security {
                owner: Some("S-1-5-21-999".into()),
                dacl: Some(acl.to_vec()),
            };
            assert!(!repairable_acl(&stranger, false, "S-1-5-21-123"));
        }

        #[test]
        fn the_profile_check_accepts_windows_capability_entries_but_not_readers() {
            let user = "S-1-5-21-123";
            let full = |sid: &str| Ace {
                kind: 0,
                flags: 3,
                mask: FULL_ACCESS,
                sid: Some(sid.into()),
            };
            let mut acl = vec![full(user), full(SYSTEM_SIDS[0]), full(SYSTEM_SIDS[1])];
            // The real profile on Windows 11 also grants traverse and
            // synchronize to capability SIDs (packaged apps); no data read.
            acl.push(Ace {
                kind: 0,
                flags: 3,
                mask: 0x0010_0020,
                sid: Some("S-1-15-3-1024-1".into()),
            });
            let sd = Security {
                owner: Some(user.into()),
                dacl: Some(acl),
            };
            assert!(private_profile(&sd, user));
            let mut read_by_all = sd.clone();
            read_by_all.dacl.as_mut().unwrap().push(Ace {
                kind: 0,
                flags: 3,
                mask: 0x1,
                sid: Some("S-1-1-0".into()),
            });
            assert!(!private_profile(&read_by_all, user));
            let mut owner_rights = sd.clone();
            owner_rights.dacl.as_mut().unwrap().push(Ace {
                kind: 0,
                flags: 3,
                mask: FULL_ACCESS,
                sid: Some("S-1-3-4".into()),
            });
            assert!(private_profile(&owner_rights, user));
        }

        #[test]
        fn restores_inheritance_and_access_on_a_temporary_windows_directory() {
            let root = std::env::temp_dir().join(format!("heffy-home-acl-{}", std::process::id()));
            let parent = root.join("profile");
            let folder = parent.join(".heffy");
            std::fs::create_dir_all(&parent).unwrap();
            std::fs::create_dir(&folder).unwrap();
            let user = trust::current_user_sid().unwrap();
            let mine = format!("*{user}:(OI)(CI)F");
            let icacls = Path::new(&heffy_windows::win::system_dirs().system32).join("icacls.exe");
            // A marker ACE that must come back through inheritance from the
            // parent once the protected DACL is replaced with an unprotected one.
            let marker = "S-1-5-11";
            let parent_acl = std::process::Command::new(&icacls)
                .arg(&parent)
                .args([
                    "/inheritance:r",
                    "/grant:r",
                    &mine,
                    "/grant:r",
                    &format!("*{marker}:(OI)(CI)R"),
                    "/Q",
                ])
                .output()
                .unwrap();
            assert!(parent_acl.status.success(), "{parent_acl:?}");
            let protected = std::process::Command::new(&icacls)
                .arg(&folder)
                .args(["/inheritance:r", "/grant:r", &mine, "/Q"])
                .output()
                .unwrap();
            assert!(protected.status.success(), "{protected:?}");
            {
                let dir = open_directory(&folder, 0x0200_0000).unwrap();
                assert!(trust::file_security(&dir).unwrap().1);
                restore_access(&dir, &user).unwrap();
                let (sd, protected) = trust::file_security(&dir).unwrap();
                assert!(!protected);
                assert_eq!(sd.owner.as_deref(), Some(user.as_str()));
                let aces = sd.dacl.unwrap();
                assert!(
                    aces.iter()
                        .any(|a| a.sid.as_deref() == Some(user.as_str()) && a.mask == FULL_ACCESS)
                );
                assert!(
                    aces.iter()
                        .any(|a| a.sid.as_deref() == Some(marker) && a.flags & 0x10 != 0),
                    "inherited from the profile: {aces:?}"
                );
            }
            std::fs::write(folder.join("probe"), b"").unwrap();
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}
