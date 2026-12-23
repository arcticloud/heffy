//! Small Win32 adapters the controller needs and no other module offers:
//! the pointer, the clipboard, DPI awareness, the console for headless
//! output, and the single-instance guard.

#[cfg(windows)]
pub use imp::*;

/// The running Heffy is this very executable (S4e, S11f): its full image
/// path as Windows compares paths (any case, `\\?\` prefix, either slash),
/// not its file name, which any program can copy. One rule for both:
/// [`heffy_windows::winlist::same_program`].
pub fn same_image(image: &str, exe: &std::path::Path) -> bool {
    heffy_windows::winlist::same_program(image, &exe.to_string_lossy())
}

/// The single-instance guard is someone else's: it existed already, or it
/// could not be made at all (S7h: a failure is not a free guard).
pub fn guard_taken(created: bool, existed: bool) -> bool {
    !created || existed
}

#[cfg(windows)]
mod imp {
    use std::sync::mpsc::Sender;
    use std::sync::{Mutex, OnceLock};

    use heffy_client_core::protocol::Point;
    use windows::Win32::Foundation::{
        ERROR_ALREADY_EXISTS, GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, WPARAM,
    };
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW,
        GetWindowThreadProcessId, MSG, RegisterClassW, RegisterWindowMessageW, SMTO_ABORTIFHUNG, SMTO_BLOCK,
        SendMessageTimeoutW, TranslateMessage, WINDOW_EX_STYLE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
    };
    use windows::core::{PCWSTR, w};

    use crate::contracts::UiAction;
    use crate::controller::ports::Wake;

    const CF_UNICODETEXT: u32 = 13;

    /// Every coordinate is a physical pixel (as the backends and overlay use).
    pub fn dpi_aware() {
        // SAFETY: a process-wide setting; fails harmlessly when already set.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
    }

    pub fn cursor() -> Option<Point> {
        let mut p = POINT::default();
        // SAFETY: writes into `p`.
        unsafe { GetCursorPos(&mut p) }.ok()?;
        Some(Point {
            x: f64::from(p.x),
            y: f64::from(p.y),
        })
    }

    pub fn copy_text(text: &str) -> Result<(), String> {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * 2;
        // SAFETY: standard clipboard sequence; the memory is handed to the
        // clipboard on success and freed by us otherwise.
        unsafe {
            OpenClipboard(None).map_err(|e| format!("clipboard: {e}"))?;
            let result = (|| -> Result<(), String> {
                EmptyClipboard().map_err(|e| e.to_string())?;
                let mem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|e| e.to_string())?;
                let dst = GlobalLock(mem) as *mut u16;
                if dst.is_null() {
                    let _ = GlobalFree(Some(mem));
                    return Err("clipboard: no memory".into());
                }
                std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                let _ = GlobalUnlock(mem);
                if let Err(e) = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))) {
                    let _ = GlobalFree(Some(mem));
                    return Err(e.to_string());
                }
                Ok(())
            })();
            let _ = CloseClipboard();
            result
        }
    }

    /// Heffy answers a voice, so its work goes before what runs in the background: with a video render or a
    /// build taking the whole processor, a command starts two to three times sooner. "Above normal" is one
    /// step up, below everything Windows keeps for itself. A class somebody chose for Heffy stays. Programs
    /// Heffy opens start at the ordinary class: Windows hands only the lower ones down.
    pub fn raise_priority() -> bool {
        use windows::Win32::System::Threading::{
            ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass, NORMAL_PRIORITY_CLASS, SetPriorityClass,
        };
        // SAFETY: the pseudo handle of this process, always valid.
        unsafe {
            let me = GetCurrentProcess();
            GetPriorityClass(me) == NORMAL_PRIORITY_CLASS.0 && SetPriorityClass(me, ABOVE_NORMAL_PRIORITY_CLASS).is_ok()
        }
    }

    /// Lets a GUI-subsystem process print to the console it was started from.
    pub fn attach_console() {
        use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        // SAFETY: fails harmlessly without a parent console.
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }

    // -------------------------------------------------------------- one instance

    type Listener = Option<(Sender<UiAction>, Wake)>;
    static OPEN: OnceLock<Mutex<Listener>> = OnceLock::new();
    static MSG_ID: OnceLock<u32> = OnceLock::new();

    fn open_message() -> u32 {
        // SAFETY: a constant string.
        *MSG_ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("HeffyApp.OpenPanel")) })
    }

    /// The process-wide guard. Held for the app's life (the handle closes
    /// with the process).
    pub struct Instance {
        #[allow(dead_code)]
        handle: HANDLE,
        /// Why this one started although the guard was taken.
        pub notice: Option<String>,
    }

    /// How long a second launch looks for the running Heffy's window.
    const FIND_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

    /// None: another Heffy runs; it was asked to open its panel. When
    /// the guard is taken but no Heffy window (of this very program file)
    /// answers within 2 s, something else squats the name: start anyway,
    /// with a notice, instead of quietly not starting at all.
    pub fn acquire() -> Option<Instance> {
        // SAFETY: a named mutex in this session's namespace.
        let (h, taken) = unsafe {
            let h = CreateMutexW(None, true, w!("Local\\HeffyApp"));
            let existed = GetLastError() == ERROR_ALREADY_EXISTS;
            let created = h.is_ok();
            (h.ok(), super::guard_taken(created, existed))
        };
        if !taken {
            return Some(Instance {
                handle: h.unwrap_or_default(),
                notice: None,
            });
        }
        let deadline = std::time::Instant::now() + FIND_WAIT;
        loop {
            if let Some(w) = running_window() {
                // Only this window, never a broadcast to every app; and only
                // the one message, which opens the panel and nothing else.
                let mut result = 0usize;
                // SAFETY: a registered message with no pointers in it.
                let answered = unsafe {
                    SendMessageTimeoutW(
                        w,
                        open_message(),
                        WPARAM(0),
                        LPARAM(0),
                        SMTO_ABORTIFHUNG | SMTO_BLOCK,
                        2000,
                        Some(&mut result),
                    )
                };
                if answered.0 != 0 {
                    return None;
                }
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Some(Instance {
            handle: h.unwrap_or_default(),
            notice: Some(
                "Another program holds Heffy's start-up lock and no Heffy answered, so this one started anyway.".into(),
            ),
        })
    }

    /// The running Heffy's instance window, when this very program file
    /// owns it, by full path (S4e, S11f: not another heffy.exe, not a
    /// leftover heffy-app.exe).
    fn running_window() -> Option<HWND> {
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        };
        // SAFETY: plain lookups; the process handle is closed below.
        unsafe {
            let hwnd = FindWindowW(w!("HeffyAppInstance"), PCWSTR::null()).ok()?;
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok =
                QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len)
                    .is_ok();
            let _ = windows::Win32::Foundation::CloseHandle(p);
            if !ok {
                return None;
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            let exe = std::env::current_exe().ok()?;
            let real = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            let theirs = real(std::path::Path::new(&path));
            (super::same_image(&path, &exe) || super::same_image(&theirs.to_string_lossy(), &real(&exe)))
                .then_some(hwnd)
        }
    }

    unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == open_message()
            && let Some(m) = OPEN.get()
            && let Ok(g) = m.lock()
            && let Some((tx, wake)) = g.as_ref()
        {
            let _ = tx.send(UiAction::OpenPanel);
            wake();
            return LRESULT(0);
        }
        // SAFETY: default handling.
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }

    /// A hidden top-level window (broadcasts skip message-only windows) that
    /// turns a second launch into `OpenPanel`.
    pub fn listen(actions: Sender<UiAction>, wake: Wake) {
        let _ = OPEN.set(Mutex::new(Some((actions, wake))));
        let _ = std::thread::Builder::new().name("heffy-instance".into()).spawn(|| {
            // SAFETY: class and window live on this thread with its loop.
            unsafe {
                let module = GetModuleHandleW(None).unwrap_or_default();
                let class = w!("HeffyAppInstance");
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(proc_),
                    hInstance: module.into(),
                    lpszClassName: class,
                    ..Default::default()
                };
                RegisterClassW(&wc);
                let _ = open_message();
                let Ok(_hwnd) = CreateWindowExW(
                    WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0),
                    class,
                    PCWSTR::null(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    Some(module.into()),
                    None,
                ) else {
                    return;
                };
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        });
    }
}

#[cfg(not(windows))]
mod other {
    use heffy_client_core::protocol::Point;
    pub fn dpi_aware() {}
    pub fn cursor() -> Option<Point> {
        None
    }
    pub fn copy_text(_: &str) -> Result<(), String> {
        Err("no clipboard here".into())
    }
    pub fn attach_console() {}
}
#[cfg(not(windows))]
pub use other::*;

#[cfg(test)]
mod tests {
    use super::{guard_taken, same_image};
    use std::path::Path;

    /// One step up from the ordinary class, once; a class somebody chose for Heffy stays.
    #[cfg(windows)]
    #[test]
    fn heffy_goes_before_background_work_unless_somebody_chose_otherwise() {
        use windows::Win32::System::Threading::{
            ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass,
            NORMAL_PRIORITY_CLASS, SetPriorityClass,
        };
        // SAFETY: the pseudo handle of this process, always valid.
        unsafe {
            let me = GetCurrentProcess();
            let before = GetPriorityClass(me);
            SetPriorityClass(me, NORMAL_PRIORITY_CLASS).unwrap();
            assert!(super::raise_priority());
            assert_eq!(GetPriorityClass(me), ABOVE_NORMAL_PRIORITY_CLASS.0);
            assert!(!super::raise_priority(), "it is there already");
            SetPriorityClass(me, BELOW_NORMAL_PRIORITY_CLASS).unwrap();
            assert!(!super::raise_priority());
            assert_eq!(GetPriorityClass(me), BELOW_NORMAL_PRIORITY_CLASS.0);
            let _ = SetPriorityClass(me, windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(before));
        }
    }

    /// S4e: another `heffy.exe` somewhere else is not the running Heffy.
    #[test]
    fn only_the_same_executable_counts_as_the_running_heffy() {
        let me = Path::new(r"C:\Program Files\Heffy\heffy.exe");
        assert!(same_image(r"C:\Program Files\Heffy\heffy.exe", me));
        assert!(
            same_image(r"c:\program files\heffy\HEFFY.EXE", me),
            "case does not matter on Windows"
        );
        assert!(same_image(r"\\?\C:\Program Files\Heffy\heffy.exe", me));
        assert!(same_image(r"C:/Program Files/Heffy/heffy.exe", me));
        assert!(
            !same_image(r"C:\Users\x\Downloads\heffy.exe", me),
            "same name, other place"
        );
        assert!(!same_image(r"C:\Program Files\Heffy\heffy.exe.bak", me));
        assert!(!same_image("", me));
    }

    /// S7h: a guard that could not be made is not a free guard.
    #[test]
    fn a_failed_guard_is_not_taken_as_free() {
        assert!(!guard_taken(true, false), "made it: ours");
        assert!(guard_taken(true, true), "it existed: another holds it");
        assert!(guard_taken(false, false), "could not make it: look for the other one");
    }
}
