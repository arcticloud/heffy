//! Process identity (OpenProcess plus GetProcessTimes) and the top-level
//! window list (EnumWindows, visible, not cloaked). The decisions are in
//! [`crate::winlist`]; this only reads the raw values.

use std::ffi::c_void;

use heffy_client_core::privacy::{ProcessProbe, WindowInfo};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, POINT, RECT, WAIT_TIMEOUT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetWindowRgnBox, RGN_ERROR, ScreenToClient};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CWP_SKIPDISABLED, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT, ChildWindowFromPointEx, EnumChildWindows, EnumWindows,
    GA_ROOT, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WDA_EXCLUDEFROMCAPTURE, WS_EX_APPWINDOW,
    WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WindowFromPoint,
};
use windows::core::{BOOL, PWSTR};

use crate::winlist::{self, RawWindow};

struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn open(pid: u32) -> Option<Process> {
    if pid == 0 {
        return None;
    }
    // SAFETY: query access plus SYNCHRONIZE (to tell a live process from an
    // exited one); the handle is owned by Process.
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) }
        .ok()
        .map(Process)
}

/// The creation time of a running process (FILETIME ticks), None when the
/// pid is gone, has exited, or cannot be opened.
pub fn start_time(pid: u32) -> Option<u64> {
    let p = open(pid)?;
    // A process object outlives its process while anyone holds a handle.
    // Signalled means exited. (GetProcessTimes' exit time is undefined while
    // the process runs, so it cannot answer this.)
    // SAFETY: a zero timeout wait on a handle we own.
    if unsafe { WaitForSingleObject(p.0, 0) } != WAIT_TIMEOUT {
        return None;
    }
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: four valid out pointers for the duration of the call.
    unsafe { GetProcessTimes(p.0, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    let t = winlist::filetime(created.dwLowDateTime, created.dwHighDateTime);
    (t != 0).then_some(t)
}

/// [`start_time`] remembered per pid for one read (a tree has thousands of
/// nodes from a handful of processes).
pub fn memo_start_time() -> impl Fn(u32) -> Option<u64> {
    let seen = std::cell::RefCell::new(std::collections::HashMap::new());
    move |pid| *seen.borrow_mut().entry(pid).or_insert_with(|| start_time(pid))
}

/// Full image path of a process (for `--private NAME`).
pub fn image_path(pid: u32) -> Option<String> {
    let p = open(pid)?;
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: buf holds len u16s; len is updated to the written length.
    unsafe { QueryFullProcessImageNameW(p.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

pub fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}

pub fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: valid out pointer; an invalid hwnd yields pid 0.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

unsafe extern "system" fn collect(h: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Vec<HWND> passed to EnumWindows or
    // EnumChildWindows below, alive for the call.
    let out = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    out.push(h);
    BOOL(1)
}

/// Every top-level window, topmost first.
pub fn raw_windows() -> Vec<RawWindow> {
    try_raw_windows().unwrap_or_default()
}

/// [`raw_windows`], or None when the list could not be read.
pub fn try_raw_windows() -> Option<Vec<RawWindow>> {
    let mut hwnds: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes into `hwnds`, which outlives the call.
    if unsafe { EnumWindows(Some(collect), LPARAM(&mut hwnds as *mut Vec<HWND> as isize)) }.is_err() {
        return None;
    }
    Some(hwnds.into_iter().map(raw_window).collect())
}

/// The class name of a window (empty when it is gone).
pub fn class_of(raw: isize) -> String {
    class_name(hwnd(raw))
}

pub fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: buf is a valid out buffer; a stale handle yields 0 characters.
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// A window's title (only read to list the windows `--private NAME`
/// considered when none matched).
pub fn title(raw: isize) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: buf is a valid out buffer; a stale handle yields 0 characters.
    let n = unsafe { GetWindowTextW(hwnd(raw), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// A Store app frame's child windows as (class, pid, hwnd); empty for any
/// other window (only the frame is ever re-attributed, see winlist::owner).
fn hosted(h: HWND, class: &str) -> Vec<(String, u32, isize)> {
    if class != winlist::FRAME_HOST_CLASS {
        return Vec::new();
    }
    children(h)
        .into_iter()
        .map(|c| (class_name(c), pid_of(c), c.0 as isize))
        .collect()
}

/// Every window inside a window, at any depth.
pub fn children(h: HWND) -> Vec<HWND> {
    let mut children: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes into `children`, which outlives the call.
    let _ = unsafe { EnumChildWindows(Some(h), Some(collect), LPARAM(&mut children as *mut Vec<HWND> as isize)) };
    children
}

/// Chromium's own windows: a browser's, an Electron app's, a web view's.
pub fn is_chromium(h: HWND) -> bool {
    class_name(h).starts_with("Chrome_WidgetWin")
}

/// An app's own window with a web view (WebView2) in it: WhatsApp, Teams.
/// Not a browser, nor an app that is a web page as a whole.
pub fn hosts_web_view(h: HWND) -> bool {
    !is_chromium(h) && children(h).into_iter().any(is_chromium)
}

/// The program that draws the web views of other apps' windows.
pub fn draws_web_views(pid: u32) -> bool {
    image_path(pid)
        .and_then(|path| crate::uia::program_name(&path))
        .is_some_and(|name| name.eq_ignore_ascii_case("msedgewebview2.exe"))
}

/// The app process a top-level window belongs to, and the window UI
/// Automation starts from (a Store app's CoreWindow, else the window).
pub fn owner_of(h: HWND) -> (u32, isize) {
    let class = class_name(h);
    let pid = pid_of(h);
    let raw = RawWindow {
        hwnd: h.0 as isize,
        pid,
        hosted: hosted(h, &class),
        frame_host: frame_host(pid, &class),
        class,
        ..Default::default()
    };
    winlist::owner(&raw)
}

/// The window's process is ApplicationFrameHost.exe; only asked for windows
/// of the Store frame class (an image path read per frame, not per window).
fn frame_host(pid: u32, class: &str) -> bool {
    class == winlist::FRAME_HOST_CLASS && image_path(pid).is_some_and(|p| winlist::is_frame_host_image(&p))
}

fn raw_window(h: HWND) -> RawWindow {
    // SAFETY: read-only queries on a window handle; a stale handle fails harmlessly.
    unsafe {
        let mut cloaked = 0u32;
        let cloaked =
            DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4).is_ok() && cloaked != 0;
        let mut r = RECT::default();
        let exact = DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .is_ok();
        if !exact {
            let _ = GetWindowRect(h, &mut r);
        }
        let mut region = RECT::default();
        let shaped = GetWindowRgnBox(h, &mut region) != RGN_ERROR;
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let class = class_name(h);
        let pid = pid_of(h);
        let mut affinity = 0u32;
        let excluded_from_capture = pid == std::process::id()
            && GetWindowDisplayAffinity(h, &mut affinity).is_ok()
            && affinity == WDA_EXCLUDEFROMCAPTURE.0;
        RawWindow {
            hwnd: h.0 as isize,
            pid,
            hosted: hosted(h, &class),
            frame_host: frame_host(pid, &class),
            class,
            visible: IsWindowVisible(h).as_bool(),
            cloaked,
            iconic: IsIconic(h).as_bool(),
            tool: ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0,
            click_through: ex & WS_EX_LAYERED.0 != 0 && ex & WS_EX_TRANSPARENT.0 != 0,
            layered: ex & WS_EX_LAYERED.0 != 0,
            no_redirect: ex & WS_EX_NOREDIRECTIONBITMAP.0 != 0,
            shaped,
            exact,
            bounds: [r.left, r.top, r.right, r.bottom],
            excluded_from_capture,
        }
    }
}

/// The window under a global point, as `WindowFromPoint` answers it, but
/// looking through Heffy's own overlay windows ([`winlist::OVERLAY_CLASS`]),
/// which sit top-most over every monitor. When the point lands on an overlay
/// the input would pass through (`all_overlays`: background mode, which
/// posts messages; otherwise only a click-through one), the first other
/// top-level window under it in z-order is taken ([`winlist::hit_top_level`])
/// and walked down to its deepest visible, enabled child, as
/// `WindowFromPoint` does.
pub fn window_at(x: i32, y: i32, all_overlays: bool) -> HWND {
    let p = POINT { x, y };
    // SAFETY: plain queries; a null or stale handle fails harmlessly.
    let (h, root) = unsafe {
        let h = WindowFromPoint(p);
        (h, GetAncestor(h, GA_ROOT))
    };
    if h.0.is_null() || !winlist::is_overlay(&class_name(root), pid_of(root)) {
        return h;
    }
    if !all_overlays && !raw_window(root).click_through {
        return h; // a real click would land on it
    }
    let Some(top) = winlist::hit_top_level(&raw_windows(), (x, y), all_overlays) else {
        return HWND::default();
    };
    let mut at = hwnd(top);
    // Down the child chain, as WindowFromPoint does (bounded, so a window
    // tree changing under the walk cannot spin).
    for _ in 0..64 {
        let mut local = p;
        // SAFETY: a window handle and an out pointer; a failed call ends the walk.
        let child = unsafe {
            if !ScreenToClient(at, &mut local).as_bool() {
                break;
            }
            ChildWindowFromPointEx(at, local, CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT)
        };
        if child.0.is_null() || child == at {
            break;
        }
        at = child;
    }
    at
}

/// Visible top-level windows with their app instance, topmost first.
pub fn windows() -> Vec<(isize, WindowInfo)> {
    winlist::window_infos(&raw_windows(), &start_time)
}

/// Processes that are Heffy although their program file says nothing
/// (a brain started from a development Python): pid and start time.
static PROTECTED: std::sync::Mutex<Vec<(u32, u64)>> = std::sync::Mutex::new(Vec::new());

/// Count `pid` (a brain this app started) as Heffy's own from now on:
/// the agent never clicks, types into, opens or brings forward its windows.
pub fn protect(pid: u32) {
    if let Some(t) = start_time(pid) {
        let mut list = PROTECTED.lock().unwrap_or_else(|e| e.into_inner());
        list.retain(|(p, t)| start_time(*p) == Some(*t));
        list.push((pid, t));
    }
}

/// Heffy itself: this process, a protected brain, or a process whose
/// program file is Heffy's ([`winlist::is_own_image`]).
pub fn is_own_pid(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }
    let protected = PROTECTED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|(p, t)| *p == pid && start_time(pid) == Some(*t));
    if protected {
        return true;
    }
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    image_path(pid).is_some_and(|image| winlist::is_own_image(&image, &exe))
}

/// A window of Heffy: its top-level window (GA_ROOT) or the window
/// itself belongs to [`is_own_pid`]. A WebView2 page's child window runs in
/// msedgewebview2.exe, but its top-level window is Heffy's.
pub fn is_own_window(h: HWND) -> bool {
    if h.0.is_null() {
        return false;
    }
    // SAFETY: a plain query; a stale handle yields null.
    let root = unsafe { GetAncestor(h, GA_ROOT) };
    let pid = pid_of(h);
    let root_pid = if root.0.is_null() { pid } else { pid_of(root) };
    is_own_pid(root_pid)
        || (pid != root_pid && is_own_pid(pid))
        || shows_data_folder(if root.0.is_null() { h } else { root })
}

/// S14c, U3-3: a window showing Heffy's data folder or a folder that holds
/// it (File Explorer on it, by the folder the shell says it shows; a file
/// dialog of any app in it or with a path into it typed; a terminal in it)
/// is as untouchable as Heffy's own windows.
fn shows_data_folder(h: HWND) -> bool {
    let mut buf = [0u16; 512];
    // SAFETY: InternalGetWindowText reads the caption without sending a
    // message, so a hung window cannot block here.
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::InternalGetWindowText(h, &mut buf) };
    (n > 0 && crate::datadir::is_data_title(&String::from_utf16_lossy(&buf[..n as usize]), &crate::datadir::dirs()))
        || super::shellview::shows_guarded(h)
}

/// The real process probe for the frame guard.
pub struct WinProbe;

impl ProcessProbe for WinProbe {
    fn start_time(&self, pid: u32) -> Option<u64> {
        start_time(pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_process_has_a_stable_start_time_and_an_exited_one_has_none() {
        let me = std::process::id();
        let t = start_time(me).expect("own start time");
        assert_eq!(start_time(me), Some(t), "the same instance answers the same time");
        assert!(image_path(me).unwrap().to_ascii_lowercase().ends_with(".exe"));

        let mut child = std::process::Command::new("cmd")
            .args(["/C", "exit 0"])
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        // `child` still holds its handle, so the pid cannot be reused yet:
        // the exited process must answer None anyway. (From public #75.)
        assert_eq!(start_time(pid), None);
        assert_eq!(start_time(0), None);
    }

    #[test]
    fn this_process_and_a_protected_child_are_own_and_others_are_not() {
        assert!(is_own_pid(std::process::id()));
        assert!(!is_own_pid(0));
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "ping -n 30 127.0.0.1 >NUL"])
            .spawn()
            .unwrap();
        let pid = child.id();
        assert!(!is_own_pid(pid), "an unrelated cmd.exe");
        protect(pid);
        assert!(is_own_pid(pid), "a protected brain");
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!is_own_pid(pid), "gone: a reused pid is not ours");
        assert!(!is_own_window(HWND::default()));
    }

    #[test]
    fn an_ordinary_window_is_its_own_owner() {
        for w in raw_windows()
            .into_iter()
            .filter(|w| w.class != winlist::FRAME_HOST_CLASS)
            .take(20)
        {
            assert_eq!(owner_of(hwnd(w.hwnd)), (w.pid, w.hwnd));
        }
    }
}
