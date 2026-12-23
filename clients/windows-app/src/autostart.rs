//! "Open Heffy when I sign in" (Settings > General): a value named
//! `Heffy` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
//! holding the quoted path of this exe, for the signed-in user only. Off
//! removes the value. The installer sets it by default on a new install and
//! removes it on a full uninstall (`Heffy.wxs`, RemoveRunValue), so keep the
//! name in step with it.
//!
//! The installer also keeps its chosen value in
//! `HKCU\Software\Heffy\Installer\StartWithWindows` ("1" or "0"), so an
//! upgrade shows the same choice. Turning the setting on or off in Heffy
//! updates that value too, so the next upgrade keeps the app's choice.
//!
//! HKCU is writable by any program running as the person, so after the first
//! sealed copy it is not a trust boundary for changing `launch_at_login`.
//! The elevated installer writes one single atomic value per user SID under
//! `HKLM\Software\Heffy\Installer\Users\<SID>`, holding the choice, a
//! unique per-run stamp and whether the options page confirmed the choice.
//! The app seals the stamp it consumed in Credential Manager. A post-setup
//! change is applied only when the record is for this user's SID, has a new
//! stamp and was confirmed by the person (or this is the first setup); an
//! unconfirmed `/passive` upgrade keeps the sealed choice. A later edit of any
//! HKCU value is ignored.

use std::path::Path;

pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const VALUE_NAME: &str = "Heffy";
/// HKCU marker written by the installer and by [`apply`], read for the
/// installer's upgrade page and as first-setup fallback for an older MSI.
pub const INSTALL_KEY: &str = r"Software\Heffy\Installer";
/// HKLM trust boundary written by the non-impersonated (SYSTEM) installer
/// action, under a subkey named with the user's SID.
pub const INSTALL_MACHINE_KEY: &str = r"Software\Heffy\Installer\Users";
/// One atomic value: `v1|<0/1>|<stamp>|<0/1 confirmed>`.
pub const INSTALL_TRANSFER_VALUE: &str = "Choice";
pub const INSTALL_CHOICE_VALUE: &str = "StartWithWindows";
/// Legacy HKCU stamp and stamp text written by each installer run.
pub const INSTALL_STAMP_VALUE: &str = "ChoiceStamp";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineTransfer {
    pub on: bool,
    pub stamp: String,
    pub confirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallerTransfer {
    pub on: bool,
    pub stamp: Option<String>,
    pub apply: bool,
}

/// The per-user machine key for one SID, e.g. `...\Users\S-1-5-21-...`.
pub fn machine_choice_key(sid: &str) -> String {
    format!(r"{INSTALL_MACHINE_KEY}\{sid}")
}

/// Parse the single atomic registry value. Any missing, extra or malformed
/// field rejects the whole record, so a partial write cannot look valid.
pub fn parse_machine_transfer(text: &str) -> Option<MachineTransfer> {
    let mut parts = text.trim().split('|');
    (parts.next()? == "v1").then_some(())?;
    let on = parse_choice(parts.next()?)?;
    let stamp = parts.next()?.trim();
    if stamp.is_empty() {
        return None;
    }
    let confirmed = match parts.next()? {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some(MachineTransfer {
        on,
        stamp: stamp.to_string(),
        confirmed,
    })
}

/// What the Run value holds: the exe, quoted, no arguments.
pub fn command(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

fn parse_choice(text: &str) -> Option<bool> {
    match text.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

#[cfg(windows)]
fn read_install_string(root: windows::Win32::System::Registry::HKEY, key_path: &str, name: &str) -> Option<String> {
    use windows::Win32::System::Registry::{RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::HSTRING;

    let key = HSTRING::from(key_path);
    let name = HSTRING::from(name);
    let mut buf = [0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            root,
            &key,
            &name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as _),
            Some(&mut size),
        )
    };
    if r.is_ok() {
        let n = (size as usize / 2).saturating_sub(1);
        Some(String::from_utf16_lossy(&buf[..n]))
    } else {
        None
    }
}

/// The unprotected HKCU marker and legacy stamp, if any.
#[cfg(windows)]
pub fn installed_transfer() -> Option<(bool, Option<String>)> {
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    if cfg!(test) {
        return None; // a Heffy installed on this computer must not change what a test sees
    }
    let choice = parse_choice(&read_install_string(
        HKEY_CURRENT_USER,
        INSTALL_KEY,
        INSTALL_CHOICE_VALUE,
    )?)?;
    Some((
        choice,
        read_install_string(HKEY_CURRENT_USER, INSTALL_KEY, INSTALL_STAMP_VALUE),
    ))
}

/// This process's user SID, cached: it chooses the per-user HKLM subkey.
#[cfg(windows)]
fn current_user_sid() -> Option<String> {
    use std::ffi::c_void;
    use std::sync::OnceLock;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
        fn GetTokenInformation(token: *mut c_void, class: i32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
        fn ConvertSidToStringSidW(sid: *mut c_void, out: *mut *mut u16) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_USER_CLASS: i32 = 1;
    static SID: OnceLock<Option<String>> = OnceLock::new();
    SID.get_or_init(|| {
        // SAFETY: the token is queried into a 512-byte aligned buffer sized
        // for TOKEN_USER, the SID string is copied before LocalFree, and the
        // token handle is closed on every return after it is opened.
        unsafe {
            let mut token: *mut c_void = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let mut buf = [0u64; 64];
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TOKEN_USER_CLASS,
                buf.as_mut_ptr().cast(),
                std::mem::size_of_val(&buf) as u32,
                &mut len,
            ) != 0;
            CloseHandle(token);
            if !ok {
                return None;
            }
            let sid = *buf.as_ptr().cast::<*mut c_void>();
            if sid.is_null() {
                return None;
            }
            let mut out: *mut u16 = std::ptr::null_mut();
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
    })
    .clone()
}

/// The installer's trusted choice, per-run stamp and confirmation flag for
/// this user's SID only, read from one atomic HKLM value.
#[cfg(windows)]
pub fn installed_machine_transfer() -> Option<MachineTransfer> {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    if cfg!(test) {
        return None; // a Heffy installed on this computer must not change what a test sees
    }
    let sid = current_user_sid()?;
    let key = machine_choice_key(&sid);
    let text = read_install_string(HKEY_LOCAL_MACHINE, &key, INSTALL_TRANSFER_VALUE)?;
    parse_machine_transfer(&text)
}

/// The sign-in choice the installer last wrote for this user, if any.
#[cfg(windows)]
pub fn installed_choice() -> Option<bool> {
    installed_transfer().map(|(on, _)| on)
}

#[cfg(not(windows))]
pub fn installed_transfer() -> Option<(bool, Option<String>)> {
    None
}

#[cfg(not(windows))]
pub fn installed_machine_transfer() -> Option<MachineTransfer> {
    None
}

#[cfg(not(windows))]
pub fn installed_choice() -> Option<bool> {
    None
}

/// First setup: prefer the trusted per-user HKLM handoff, and fall back to
/// the old HKCU marker so an MSI without the machine record still gives task
/// E the installer's answer once.
pub fn setup_choice() -> Option<(bool, Option<String>)> {
    if let Some(m) = installed_machine_transfer() {
        return Some((m.on, Some(m.stamp)));
    }
    installed_transfer()
}

/// Decide what the protected settings should take from an installer run.
/// The first setup (no protected copy) takes the trusted per-user record even
/// when unconfirmed, and an older MSI's HKCU fallback. Once a copy is sealed,
/// the same stamp is ignored completely, a new confirmed stamp transfers its
/// choice, and a new unconfirmed stamp (`/passive`/silent upgrade) is consumed
/// without changing the sealed choice (`apply = false`). Without HKLM, HKCU is
/// read only when no protected copy exists yet.
pub fn trusted_installer_transfer(
    had_protected_copy: bool,
    stored_stamp: Option<&str>,
    machine: Option<(bool, &str, bool)>,
    legacy_choice: Option<bool>,
) -> Option<InstallerTransfer> {
    match machine {
        Some((on, stamp, confirmed)) => {
            if !had_protected_copy {
                Some(InstallerTransfer {
                    on,
                    stamp: Some(stamp.to_string()),
                    apply: true,
                })
            } else if stored_stamp == Some(stamp) {
                None
            } else {
                Some(InstallerTransfer {
                    on,
                    stamp: Some(stamp.to_string()),
                    apply: confirmed,
                })
            }
        }
        None if !had_protected_copy => legacy_choice.map(|on| InstallerTransfer {
            on,
            stamp: None,
            apply: true,
        }),
        None => None,
    }
}

/// Keeps the installer's own record in step with the app's setting.
#[cfg(windows)]
fn remember_choice(on: bool) {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    use windows::core::HSTRING;

    let key = HSTRING::from(INSTALL_KEY);
    let name = HSTRING::from(INSTALL_CHOICE_VALUE);
    let text = if on { "1" } else { "0" };
    let data: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // Best effort: the Run value is what turns the setting on or off.
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            (data.len() * 2) as u32,
        );
    }
}

/// Sets or removes the Run value for this exe.
#[cfg(windows)]
pub fn apply(on: bool) -> Result<(), String> {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
    use windows::core::HSTRING;

    let key = HSTRING::from(RUN_KEY);
    let name = HSTRING::from(VALUE_NAME);
    if on {
        let exe = std::env::current_exe().map_err(|e| format!("Open Heffy when I sign in: {e}"))?;
        let data: Vec<u16> = command(&exe).encode_utf16().chain(std::iter::once(0)).collect();
        let r = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                &name,
                REG_SZ.0,
                Some(data.as_ptr().cast()),
                (data.len() * 2) as u32,
            )
        };
        if r != ERROR_SUCCESS {
            return Err(format!("Could not turn on Open Heffy when I sign in (error {})", r.0));
        }
    } else {
        let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &name) };
        if r != ERROR_SUCCESS && r != ERROR_FILE_NOT_FOUND {
            return Err(format!("Could not turn off Open Heffy when I sign in (error {})", r.0));
        }
    }
    remember_choice(on);
    Ok(())
}

#[cfg(not(windows))]
pub fn apply(_on: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_value_is_the_quoted_exe() {
        assert_eq!(
            command(Path::new(r"C:\Program Files\Heffy\bin\heffy.exe")),
            r#""C:\Program Files\Heffy\bin\heffy.exe""#
        );
        assert_eq!(VALUE_NAME, "Heffy");
        assert_eq!(INSTALL_KEY, r"Software\Heffy\Installer");
        assert_eq!(INSTALL_MACHINE_KEY, r"Software\Heffy\Installer\Users");
        assert_eq!(INSTALL_TRANSFER_VALUE, "Choice");
        assert_eq!(INSTALL_CHOICE_VALUE, "StartWithWindows");
        assert_eq!(INSTALL_STAMP_VALUE, "ChoiceStamp");
        assert_eq!(
            machine_choice_key("S-1-5-21-1-2-3-1001"),
            r"Software\Heffy\Installer\Users\S-1-5-21-1-2-3-1001"
        );
    }

    #[test]
    fn the_installer_choice_reads_only_bits() {
        assert_eq!(parse_choice("1"), Some(true));
        assert_eq!(parse_choice("0"), Some(false));
        assert_eq!(parse_choice(" yes "), None);
        assert_eq!(parse_choice(""), None);
    }

    #[cfg(windows)]
    #[test]
    fn the_current_user_sid_names_the_per_user_machine_key() {
        let sid = current_user_sid().expect("this process has a user SID");
        assert!(sid.starts_with("S-1-"), "{sid}");
        let key = machine_choice_key(&sid);
        assert!(key.starts_with(r"Software\Heffy\Installer\Users\S-1-"), "{key}");
    }

    #[test]
    fn the_machine_record_is_one_strict_atomic_value() {
        assert_eq!(
            parse_machine_transfer("v1|1|run1|1"),
            Some(MachineTransfer {
                on: true,
                stamp: "run1".into(),
                confirmed: true,
            })
        );
        assert_eq!(
            parse_machine_transfer("v1|0|run2|0"),
            Some(MachineTransfer {
                on: false,
                stamp: "run2".into(),
                confirmed: false,
            })
        );
        assert_eq!(parse_machine_transfer("v1|1||1"), None);
        assert_eq!(parse_machine_transfer("v1|1|run1"), None);
        assert_eq!(parse_machine_transfer("v1|1|run1|1|extra"), None);
        assert_eq!(parse_machine_transfer("v2|1|run1|1"), None);
        assert_eq!(parse_machine_transfer("v1|yes|run1|1"), None);
        assert_eq!(parse_machine_transfer("v1|1|run1|maybe"), None);
        assert_eq!(parse_machine_transfer(""), None);
    }

    #[test]
    fn only_a_confirmed_new_installer_run_changes_a_sealed_choice() {
        // First setup (no protected copy) takes the trusted per-user record
        // even when it is unconfirmed (/passive install).
        assert_eq!(
            trusted_installer_transfer(false, None, Some((true, "run1", false)), Some(false)),
            Some(InstallerTransfer {
                on: true,
                stamp: Some("run1".into()),
                apply: true,
            })
        );
        // An older MSI without HKLM still gives first setup its HKCU answer.
        assert_eq!(
            trusted_installer_transfer(false, None, None, Some(false)),
            Some(InstallerTransfer {
                on: false,
                stamp: None,
                apply: true,
            })
        );
        // Once sealed with run1, any HKCU values are ignored while the same
        // trusted record stays in HKLM.
        assert_eq!(
            trusted_installer_transfer(true, Some("run1"), Some((false, "run1", true)), Some(true)),
            None
        );
        // A confirmed new installer run transfers its choice once.
        assert_eq!(
            trusted_installer_transfer(true, Some("run1"), Some((false, "run2", true)), Some(true)),
            Some(InstallerTransfer {
                on: false,
                stamp: Some("run2".into()),
                apply: true,
            })
        );
        // An unconfirmed /passive upgrade consumes the new stamp but keeps
        // the sealed launch_at_login choice.
        assert_eq!(
            trusted_installer_transfer(true, Some("run1"), Some((false, "run2", false)), Some(true)),
            Some(InstallerTransfer {
                on: false,
                stamp: Some("run2".into()),
                apply: false,
            })
        );
        // An old protected copy with no stamp takes a new unconfirmed record
        // the same way: consume stamp, keep sealed choice.
        assert_eq!(
            trusted_installer_transfer(true, None, Some((true, "run1", false)), Some(false)),
            Some(InstallerTransfer {
                on: true,
                stamp: Some("run1".into()),
                apply: false,
            })
        );
        // Without HKLM and with a sealed copy, the HKCU marker is ignored.
        assert_eq!(trusted_installer_transfer(true, Some("run1"), None, Some(false)), None);
        assert_eq!(trusted_installer_transfer(true, None, None, Some(true)), None);
    }
}
