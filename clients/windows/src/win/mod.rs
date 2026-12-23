//! The real Windows backends. Compiled on Windows only; every decision they
//! make lives in the OS-neutral modules next to this one, tested on any OS.

pub mod ax;
pub mod capture;
pub mod input;
pub mod jpeg;
pub mod monitor;
pub mod open;
pub mod probe;
pub mod secure;
pub mod shellview;
pub mod system;

use heffy_client_core::backend::Backends;
use heffy_client_core::privacy::TargetBinding;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetAwarenessFromDpiAwarenessContext, GetThreadDpiAwarenessContext,
    SetProcessDpiAwarenessContext,
};

use crate::open::SystemDirs;
use crate::winlist;

/// Windows' own folders as the system reports them (GetSystemDirectoryW,
/// GetSystemWindowsDirectoryW), never from the environment. Empty when a
/// read fails.
pub fn system_dirs() -> SystemDirs {
    fn read(f: unsafe fn(Option<&mut [u16]>) -> u32) -> String {
        let mut buf = [0u16; 520];
        // SAFETY: a sized buffer; the call writes at most its length.
        let n = unsafe { f(Some(&mut buf)) } as usize;
        if n == 0 || n >= buf.len() {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..n])
    }
    use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetSystemWindowsDirectoryW};
    SystemDirs {
        system32: read(GetSystemDirectoryW),
        windows: read(GetSystemWindowsDirectoryW),
    }
}

/// True when this process runs with administrator rights. `Err` when the
/// token could not be read: the caller treats that as a refusal too.
pub fn process_elevated() -> windows::core::Result<bool> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token = HANDLE::default();
    let mut elevated = TOKEN_ELEVATION::default();
    let mut size = 0u32;
    // SAFETY: the pseudo process handle, an out-token owned on success, and
    // a buffer sized for TokenElevation.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let result = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevated as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        let _ = CloseHandle(token);
        result?;
    }
    Ok(elevated.TokenIsElevated != 0)
}

/// First thing in `main` of both executables, before any other thread:
/// DLLs load from System32 only (S4b: not the current folder, not PATH, not
/// the program's own folder; nothing Heffy needs ships next to it), and the
/// current folder becomes System32 (S2), so nothing started or loaded by a
/// bare name can come from the folder the user ran Heffy in (a cloned
/// repository, an unpacked archive, Downloads).
pub fn harden_process() -> Result<(), String> {
    use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};
    // SAFETY: a process-wide loader setting, made before other threads start.
    let restricted = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_ok();
    check_startup(restricted, &system_dirs().system32, |dir| {
        std::env::set_current_dir(dir)
    })
}

fn check_startup(
    restricted: bool,
    system32: &str,
    change_dir: impl FnOnce(&str) -> std::io::Result<()>,
) -> Result<(), String> {
    if !restricted {
        return Err("Windows could not restrict DLL loading to System32.".into());
    }
    if system32.is_empty() {
        return Err("Windows could not locate System32.".into());
    }
    change_dir(system32).map_err(|e| format!("Could not set the working folder to System32: {e}"))
}

/// Once per process, on the thread that runs the session: per-monitor DPI
/// awareness (every coordinate is a physical pixel) and a COM apartment.
/// Fails, and so no frame is ever captured, when the thread did not end up
/// per-monitor aware (S11e).
pub fn init() -> Result<(), String> {
    // SAFETY: process-wide settings, called before any window or COM object.
    unsafe {
        // Fails when already set (by a manifest or the app's UI); what counts
        // is the awareness this thread really has, checked next.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        crate::frame::require_per_monitor(GetAwarenessFromDpiAwarenessContext(GetThreadDpiAwarenessContext()).0)?;
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        if hr.is_err() {
            return Err(format!("COM: {}", windows::core::Error::from(hr)));
        }
    }
    Ok(())
}

/// The app instance for `--private NAME`: the process of the topmost visible
/// window whose executable is NAME.exe (a Store app's through its frame).
/// When none matches, the error lists the windows that were considered.
pub fn find_target(name: &str) -> Result<TargetBinding, String> {
    let target = winlist::find_target_in(
        &probe::raw_windows(),
        name,
        &probe::memo_start_time(),
        &probe::image_path,
        &probe::title,
    )?;
    if probe::is_own_pid(target.pid) {
        return Err("Private mode cannot share this app itself: pick the app you want help with".into());
    }
    Ok(target)
}

/// UI Automation clients made at the same moment on two threads of one
/// process can fail (E_FAIL from their first calls), and the session would
/// not start: whoever makes one holds this meanwhile.
fn making_a_client() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Capture, UI Automation, input and the process probe. `target` is the
/// bound instance in Private mode; None for full screen.
pub fn backends(target: Option<TargetBinding>, background: bool) -> Result<Backends, String> {
    Ok(Backends {
        capture: Box::new(capture::WinCapture::new(target)?),
        ax: Box::new(ax::WinAx::new(background)?),
        input: Box::new(input::WinInput::with_open(open::OpenConfig::system())),
        probe: Box::new(probe::WinProbe),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn both_startup_protections_must_succeed() {
        let dir = r"C:\Windows\System32";
        assert!(super::check_startup(false, dir, |_| panic!("loader failed")).is_err());
        assert!(super::check_startup(true, "", |_| panic!("missing System32")).is_err());
        assert!(super::check_startup(true, dir, |_| Err(std::io::ErrorKind::PermissionDenied.into())).is_err());
        assert!(
            super::check_startup(true, dir, |path| {
                assert_eq!(path, dir);
                Ok(())
            })
            .is_ok()
        );
    }

    #[test]
    fn windows_folders_come_from_the_system_and_hold_the_well_known_programs() {
        let d = super::system_dirs();
        assert!(d.system32.to_lowercase().ends_with(r"\system32"), "{d:?}");
        assert!(std::path::Path::new(&d.windows).join("explorer.exe").is_file(), "{d:?}");
        for n in [
            "notepad",
            "cmd",
            "powershell",
            "task manager",
            "control panel",
            "explorer",
        ] {
            let e = crate::open::well_known(n, &d).unwrap();
            let crate::open::Launch::Shell(f) = e.launch else {
                panic!("{n}")
            };
            assert!(std::path::Path::new(&f).is_file(), "{n}: {f}");
        }
    }

    /// The scan threads and the session make their UI Automation clients at the same moment.
    #[test]
    fn every_start_gets_its_backends() {
        super::init().unwrap();
        for _ in 0..5 {
            let _scans = super::secure::SecureMask::new();
            super::ax::WinAx::new(false).unwrap();
        }
    }

    /// S11e: after init the session thread is per-monitor aware, or init fails.
    #[test]
    fn init_leaves_the_thread_per_monitor_aware() {
        super::init().unwrap();
        // SAFETY: plain queries of this thread's DPI context.
        let a = unsafe {
            windows::Win32::UI::HiDpi::GetAwarenessFromDpiAwarenessContext(
                windows::Win32::UI::HiDpi::GetThreadDpiAwarenessContext(),
            )
        };
        assert_eq!(a.0, 2);
    }
}
