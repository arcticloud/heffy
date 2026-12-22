//! The shell on Windows: a message-only window (wakes, hotkeys, the tick
//! timer), a hidden window for the tray icon, the panel (a borderless,
//! top-most acrylic popup) and the Settings, History and Onboarding windows
//! (Mica), each hosting one WebView2 controller. Everything runs on the UI
//! thread; window procedures only queue events, which `run` handles with
//! `&mut Shell` after every dispatched message.

use super::geom::{self, Rect};
use super::icon;
use super::page::{self, PageKind, PageMsg, UiExtras};
use crate::contracts::{AppView, BrainState, BuddyState, Shortcut, UiAction, UpdateView, Waker};
use crate::hotkeys;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    ProcessFailedEventHandler, WebMessageReceivedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, GetMonitorInfoW, GetStockObject, HBRUSH, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForSystem,
    GetDpiForWindow, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_LARGE_ICON, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect,
    Shell_NotifyIconW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Interface, PCSTR, PCWSTR, PWSTR, w};

const WM_APP_WAKE: u32 = WM_APP + 1;
const WM_APP_TRAY: u32 = WM_APP + 2;
/// The keyboard hook saw a person press the open-panel shortcut.
const WM_APP_OPEN: u32 = WM_APP + 3;
const TIMER_TICK: usize = 1;
const TRAY_UID: u32 = 1;
/// NIN_SELECT | NINF_KEY: the icon chosen with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

const ROLE_MSG: isize = 1;
const ROLE_TRAY: isize = 2;
const ROLE_PANEL: isize = 3;
const ROLE_WINDOW: isize = 4;

const MENU_OPEN: usize = 10;
const MENU_SETTINGS: usize = 11;
const MENU_HISTORY: usize = 12;
const MENU_QUIT: usize = 13;
const MENU_UPDATE: usize = 14;
const MENU_FIX: usize = 15;
const MENU_ANSWER: usize = 16;
const MENU_STOP: usize = 17;

/// Panel width and the gap to the taskbar and screen edges, in DIP.
const PANEL_WIDTH: f64 = 376.0;
const PANEL_GAP: f64 = 12.0;

/// What window procedures and WebView2 callbacks tell the shell.
enum Ev {
    TrayClick,
    /// The tray icon chosen with the keyboard.
    TrayKey,
    TrayMenu,
    TrayRecreate,
    OpenKey,
    Deactivated,
    Close(isize),
    Env(Result<ICoreWebView2Environment, String>),
    Controller(isize, Result<ICoreWebView2Controller, String>),
    Message(isize, String),
    /// A message from a document that is not the page the shell loaded.
    Foreign(isize, String),
    Crashed(isize),
}

impl Ev {
    fn name(&self) -> &'static str {
        match self {
            Ev::TrayClick => "tray click",
            Ev::TrayKey => "tray key",
            Ev::TrayMenu => "tray menu",
            Ev::TrayRecreate => "tray recreate",
            Ev::OpenKey => "open key",
            Ev::Deactivated => "deactivated",
            Ev::Close(_) => "close",
            Ev::Env(_) => "environment",
            Ev::Controller(_, _) => "controller",
            Ev::Message(_, _) => "message",
            Ev::Foreign(_, _) => "foreign message",
            Ev::Crashed(_) => "crashed",
        }
    }
}

thread_local! {
    static QUEUE: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static TICK_DUE: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    /// Where the tray menu's Quit and Check-for-updates items were, as read
    /// while the menu was on screen (the menu window is gone when it ends).
    static MENU_ITEMS: RefCell<Vec<(usize, [i32; 4])>> = const { RefCell::new(Vec::new()) };
    /// hwnd -> controller, for resizing during the modal size loop.
    static CONTROLLERS: RefCell<Vec<(isize, ICoreWebView2Controller)>> = const { RefCell::new(Vec::new()) };
    /// hwnd -> minimum client size in DIP.
    static MIN_SIZE: RefCell<Vec<(isize, (i32, i32))>> = const { RefCell::new(Vec::new()) };
}

fn push(ev: Ev) {
    QUEUE.with(|q| q.borrow_mut().push_back(ev));
}

fn pop() -> Option<Ev> {
    QUEUE.with(|q| q.borrow_mut().pop_front())
}

fn controller_for(hwnd: HWND) -> Option<ICoreWebView2Controller> {
    CONTROLLERS.with(|c| {
        c.try_borrow()
            .ok()
            .and_then(|c| c.iter().find(|(h, _)| *h == hwnd.0 as isize).map(|(_, c)| c.clone()))
    })
}

/// WebView2 fills the client area. Only translate its origin, since the
/// native window and the mouse hook already use physical pixels.
fn panel_click(hwnd: HWND, json: &str) -> bool {
    let r = client_rect(hwnd);
    let mut p = POINT::default();
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || !windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut p).as_bool() {
            return false;
        }
    }
    super::clicks::take_panel_click([p.x, p.y, p.x + r.right, p.y + r.bottom], json)
}

fn client_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    r
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let role = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    match msg {
        WM_APP_WAKE => {
            TICK_DUE.set(true);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_TICK => {
            TICK_DUE.set(true);
            return LRESULT(0);
        }
        WM_APP_TRAY => {
            match (lp.0 as u32) & 0xFFFF {
                NIN_SELECT => push(Ev::TrayClick),
                NIN_KEYSELECT => push(Ev::TrayKey),
                WM_CONTEXTMENU => push(Ev::TrayMenu),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_APP_OPEN if role == ROLE_MSG => {
            push(Ev::OpenKey);
            return LRESULT(0);
        }
        WM_ACTIVATE if role == ROLE_PANEL => {
            if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                push(Ev::Deactivated);
            }
        }
        WM_SIZE if role == ROLE_PANEL || role == ROLE_WINDOW => {
            if let Some(c) = controller_for(hwnd) {
                unsafe {
                    let _ = c.SetBounds(client_rect(hwnd));
                }
            }
        }
        WM_SETFOCUS if role == ROLE_PANEL || role == ROLE_WINDOW => {
            if let Some(c) = controller_for(hwnd) {
                unsafe {
                    let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                }
                return LRESULT(0);
            }
        }
        WM_GETMINMAXINFO if role == ROLE_WINDOW => {
            let min = MIN_SIZE.with(|m| m.borrow().iter().find(|(h, _)| *h == hwnd.0 as isize).map(|(_, s)| *s));
            if let Some((w, h)) = min {
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let style = WINDOW_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32);
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: geom::scale(w as f64, dpi),
                    bottom: geom::scale(h as f64, dpi),
                };
                unsafe {
                    let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE::default(), dpi);
                    let info = &mut *(lp.0 as *mut MINMAXINFO);
                    info.ptMinTrackSize = POINT {
                        x: r.right - r.left,
                        y: r.bottom - r.top,
                    };
                }
                return LRESULT(0);
            }
        }
        WM_DPICHANGED if role == ROLE_WINDOW => {
            let r = unsafe { &*(lp.0 as *const RECT) };
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            return LRESULT(0);
        }
        WM_DPICHANGED if role == ROLE_PANEL => return LRESULT(0),
        WM_WTSSESSION_CHANGE => {
            crate::desk::session_change(wp.0 as u32);
            TICK_DUE.set(true);
            return LRESULT(0);
        }
        // G2-1: the menu is on screen now, so this is when an item can be asked
        // where it is; the tray menu reads the two items that start something.
        WM_MENUSELECT if role == ROLE_TRAY => note_menu_item(wp, lp),
        WM_DPICHANGED if role == ROLE_TRAY => {
            push(Ev::TrayRecreate);
            return LRESULT(0);
        }
        WM_CLOSE if role == ROLE_WINDOW => {
            push(Ev::Close(hwnd.0 as isize));
            return LRESULT(0);
        }
        WM_CLOSE if role == ROLE_PANEL => {
            push(Ev::Deactivated);
            return LRESULT(0);
        }
        m if m != 0 && m == TASKBAR_CREATED.get() => {
            push(Ev::TrayRecreate);
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// A highlighted item of the live tray menu: Quit and Check for updates are
/// kept with their place on screen.
fn note_menu_item(wp: WPARAM, lp: LPARAM) {
    let id = wp.0 & 0xFFFF;
    let flags = (wp.0 >> 16) & 0xFFFF;
    if flags & (MF_POPUP.0 as usize) != 0 || (id != MENU_QUIT && id != MENU_UPDATE) || lp.0 == 0 {
        return;
    }
    let menu = HMENU(lp.0 as *mut _);
    // SAFETY: the menu handle comes with WM_MENUSELECT and is alive during it.
    unsafe {
        for pos in 0..GetMenuItemCount(Some(menu)).max(0) as u32 {
            if GetMenuItemID(menu, pos as i32) as usize != id {
                continue;
            }
            let mut r = RECT::default();
            if GetMenuItemRect(None, menu, pos, &mut r).is_ok() && r.right > r.left && r.bottom > r.top {
                MENU_ITEMS.with_borrow_mut(|v| {
                    v.retain(|(i, _)| *i != id);
                    v.push((id, [r.left, r.top, r.right, r.bottom]));
                });
            }
        }
    }
}

/// A tray menu item picked by a person (G2-1): a click of either button
/// inside the item's own rectangle (read while the menu was up; with no
/// rectangle no click counts), or a real Enter or Q after the menu opened.
fn tray_pick_is_real(
    rect: Option<[i32; 4]>,
    key: bool,
    mut click: impl FnMut(super::clicks::Button, &[i32; 4]) -> bool,
) -> bool {
    let by_click =
        rect.is_some_and(|r| click(super::clicks::Button::Left, &r) || click(super::clicks::Button::Right, &r));
    key || by_click
}

/// A new question (its id is new) or a new brain error appeared in `new`:
/// the shell shows the panel once for it when it is closed (UX-3a). The
/// same question ticking down its timer or the same error staying put is
/// not new, so a panel the person hid is not reopened on every tick.
fn needs_panel_for(old: &AppView, new: &AppView) -> bool {
    let old_confirm = old.confirm.as_ref().map(|c| &c.id);
    let new_confirm = new.confirm.as_ref().map(|c| &c.id);
    if new_confirm.is_some() && new_confirm != old_confirm {
        return true;
    }
    new.cant_think.is_some() && new.cant_think != old.cant_think
}

struct WakeHandle {
    hwnd: isize,
    pending: Arc<AtomicBool>,
}

impl Waker for WakeHandle {
    fn wake(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            unsafe {
                let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_APP_WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

struct Host {
    kind: PageKind,
    hwnd: HWND,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    /// The language the page was built in (`en` or `ru`).
    lang: &'static str,
    /// The page's script runs and has the view.
    ready: bool,
    /// The page has drawn its first view.
    painted: bool,
    /// The last view JSON posted.
    sent: String,
    /// Show the window once the page has drawn.
    show_when_painted: bool,
    /// A `ui_nav` to post once the page is ready.
    nav: Option<String>,
}

/// Owns the UI thread: a hidden message window, the tray icon, the WebView2
/// panel and windows, the talk-key hook and the open-panel hotkey.
pub struct Shell {
    actions: Sender<UiAction>,
    msg_hwnd: HWND,
    tray_hwnd: HWND,
    env: Option<ICoreWebView2Environment>,
    env_error: Option<String>,
    hosts: Vec<Host>,
    view: AppView,
    extras: UiExtras,
    backdrop: bool,
    devtools: bool,
    tray_icon: Option<HICON>,
    /// The tray shows the Drop with the red dot: the microphone is open for
    /// the wake word (S20).
    tray_listening: bool,
    tray_added: bool,
    tray_tip: String,
    talk: Shortcut,
    open: Shortcut,
    hook: Option<hotkeys::TalkHook>,
    recording: bool,
    /// The model may see Heffy's windows (`see_heffy`): their
    /// display affinity, as the overlay's.
    see_heffy: SeeHeffy,
    /// WebView2 refreshes owed after the display affinity changed, with the
    /// shield's affinity epoch last answered for.
    refresh: RefreshQueue,
    panel_visible: bool,
    panel_hidden_at: Option<Instant>,
    /// The question the panel last showed while it was open (U3-10).
    confirm_seen: Option<String>,
    /// The first-check notice for updates was on screen in the panel (told once).
    update_notice_told: bool,
    panel_anchor: Option<Rect>,
    /// The panel page's natural height, CSS px.
    panel_css_height: f64,
    wake_pending: Arc<AtomicBool>,
    quitting: bool,
    cleaned: bool,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    let mut i = 0;
    for u in s.encode_utf16() {
        if i >= n {
            break;
        }
        dst[i] = u;
        i += 1;
    }
    dst[i] = 0;
}

fn instance() -> Option<HINSTANCE> {
    unsafe { GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0)) }
}

/// Dark context menus (Windows 10 1903+): uxtheme's SetPreferredAppMode
/// (ordinal 135, ForceDark = 2) and FlushMenuThemes (136). Not in the
/// headers, used by Explorer, Notepad++ and Terminal; absent means light.
fn force_dark_menus() {
    unsafe {
        let Ok(ux) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else {
            return;
        };
        if let Some(f) = GetProcAddress(ux, PCSTR(135 as *const u8)) {
            let set: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set(2);
        }
        if let Some(f) = GetProcAddress(ux, PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}

fn register_class(name: PCWSTR, brush: Option<HBRUSH>) {
    unsafe {
        let dpi = GetDpiForSystem();
        let big = icon::mark_icon(GetSystemMetricsForDpi(SM_CXICON, dpi) as u32);
        let small = icon::mark_icon(GetSystemMetricsForDpi(SM_CXSMICON, dpi) as u32);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance().unwrap_or_default(),
            hIcon: big.unwrap_or_default(),
            hIconSm: small.unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: brush.unwrap_or_default(),
            lpszClassName: name,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
}

fn set_role(hwnd: HWND, role: isize) {
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, role);
    }
}

/// Windows "apps use light theme" is off (dark when unknown). The pages
/// follow it through prefers-color-scheme; the title bar and the colour
/// behind the page follow it here.
fn apps_dark() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut n),
        )
    };
    r.is_err() || v == 0
}

/// A title bar in the app theme, rounded corners and the system backdrop
/// (Mica for windows, acrylic for the panel). False when Windows has no backdrop.
fn style_window(hwnd: HWND, panel: bool, want_backdrop: bool) -> bool {
    unsafe {
        let dark = BOOL(apps_dark() as i32);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
        if !want_backdrop {
            return false;
        }
        let kind = if panel {
            DWMSBT_TRANSIENTWINDOW
        } else {
            DWMSBT_MAINWINDOW
        };
        let ok = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &kind as *const _ as _, 4).is_ok();
        if ok {
            let m = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
        }
        ok
    }
}

/// Heffy's own windows stay visible to ordinary screenshots (Win+Shift+S,
/// OBS, Snipping Tool); [`super::shield`] hides them from screen capture only
/// during the grab of a frame for the model, unless the user lets the model
/// see Heffy. A page on screen then cannot show the agent the Settings window
/// to click. A refusal holds frames while the window shows (S11c).
fn set_capture_affinity(hwnd: HWND, visible: bool) {
    if let Err(e) = super::shield::set_affinity(hwnd, visible) {
        eprintln!("heffy: {e}");
    }
}

/// Tells a WebView2 host to look again at where its parent window is and how
/// big its surface is. After a window's display affinity changes, WebView2
/// can stop compositing and leave a grey empty rectangle until it is told
/// again (the "Let the model see Heffy" toggle did this to the panel). The
/// page itself stays: no reload, no pause, `painted` stays as it was.
fn refresh_webview(controller: &ICoreWebView2Controller, hwnd: HWND) -> bool {
    unsafe {
        let r = client_rect(hwnd);
        refresh_flow(
            || controller.NotifyParentWindowPositionChanged().is_ok(),
            |n| controller.SetBounds(n).is_ok(),
            |b| controller.SetBounds(b).is_ok(),
            r,
        )
    }
}

/// The steps of one WebView2 refresh over injected controller calls
/// (`notify` = NotifyParentWindowPositionChanged, `nudge` and `restore` =
/// SetBounds with a one-pixel nudge and the real rect). A refused step does
/// not stop the following ones: the bounds are restored even when the
/// notify or the nudge was refused, so an earlier failed refresh cannot
/// leave the host undersized forever. The refresh only counts as done when
/// the notify, the required nudge (for a normal rect), and the real bounds
/// restore all went through.
fn refresh_flow(
    mut notify: impl FnMut() -> bool,
    mut nudge: impl FnMut(RECT) -> bool,
    mut restore: impl FnMut(RECT) -> bool,
    r: RECT,
) -> bool {
    let notified = notify();
    let bounds_ok = if r.right - r.left > 2 && r.bottom - r.top > 2 {
        // SetBounds with the very same rect can be dropped as a no-op,
        // so nudge one pixel and set the real rect right after.
        let shifted = RECT {
            left: r.left,
            top: r.top,
            right: r.right - 1,
            bottom: r.bottom - 1,
        };
        let nudged = nudge(shifted);
        // The restore always runs, even when the nudge was refused, so an
        // earlier failed refresh cannot leave the host undersized forever.
        let restored = restore(r);
        nudged && restored
    } else {
        restore(r)
    };
    notified && bounds_ok
}

/// One hosted window as the "Let the model see Heffy" toggle and the
/// refresh queue see it. The real `Host` answers from its WebView2
/// controller; tests inject a fake one.
trait PaintHost {
    fn hwnd(&self) -> isize;
    /// A WebView2 controller is attached to this window.
    fn live(&self) -> bool;
    /// Tells the WebView2 to look again at its parent position and bounds.
    /// False when the refresh was refused (it is retried later).
    fn refresh(&mut self) -> bool;
}

impl PaintHost for Host {
    fn hwnd(&self) -> isize {
        self.hwnd.0 as isize
    }

    fn live(&self) -> bool {
        self.controller.is_some()
    }

    fn refresh(&mut self) -> bool {
        match &self.controller {
            Some(c) => refresh_webview(c, self.hwnd),
            None => true, // the window has no WebView now: done
        }
    }
}

/// The "Let the model see Heffy" toggle as the shell applies it. The display
/// affinity goes on each top-level window only, and each live WebView2 host
/// is refreshed right after so it keeps painting. A page that has painted
/// stays painted: the toggle never resets or reloads it.
#[derive(Debug)]
struct SeeHeffy {
    on: bool,
}

impl SeeHeffy {
    fn new(on: bool) -> Self {
        SeeHeffy { on }
    }

    fn on(&self) -> bool {
        self.on
    }

    /// Applies `on` when it changed, in two phases so a capture that starts
    /// during the change cannot mix the two policies (owner bug 4, review):
    /// first the affinity of every top-level window is set in one shield
    /// transaction, then every live WebView2 host is refreshed. Every host
    /// keeps its `painted` state. Answers whether the toggle changed, and
    /// which live hosts failed to refresh (they are retried on the next UI
    /// ticks).
    fn apply(
        &mut self,
        on: bool,
        hosts: &mut [&mut dyn PaintHost],
        affinity: impl FnOnce(&[isize], bool),
    ) -> (bool, Vec<isize>) {
        if self.on == on {
            return (false, Vec::new());
        }
        self.on = on;
        let hwnds: Vec<isize> = hosts.iter().map(|h| h.hwnd()).collect();
        affinity(&hwnds, on);
        let mut failed = Vec::new();
        for h in hosts.iter_mut() {
            if h.live() && !h.refresh() {
                failed.push(h.hwnd());
            }
        }
        (true, failed)
    }
}

/// WebView2 refreshes owed after the display affinity changed: on a new
/// affinity epoch every live host is queued, and a host whose refresh failed
/// (a refused nudge or bounds restore) stays queued and is retried on the
/// next UI ticks, so it cannot sit undersized until the next change (owner
/// bug 4, review).
#[derive(Debug)]
struct RefreshQueue {
    /// The shield's affinity epoch the queue last answered for.
    seen: u64,
    /// Hosts (by HWND) still owed a successful refresh.
    pending: Vec<isize>,
}

impl RefreshQueue {
    fn new(seen: u64) -> Self {
        RefreshQueue {
            seen,
            pending: Vec::new(),
        }
    }

    /// One UI tick: a new affinity epoch queues every live host first, then
    /// every queued host is tried once and the ones that fail stay for the
    /// next tick. Answers whether any refresh was asked.
    fn tick(&mut self, epoch: u64, hosts: &mut [&mut dyn PaintHost]) -> bool {
        if epoch != self.seen {
            self.seen = epoch;
            for h in hosts.iter() {
                if h.live() && !self.pending.contains(&h.hwnd()) {
                    self.pending.push(h.hwnd());
                }
            }
        }
        if self.pending.is_empty() {
            return false;
        }
        let queue = std::mem::take(&mut self.pending);
        let mut failed = Vec::new();
        for hwnd in queue {
            match hosts.iter_mut().find(|h| h.hwnd() == hwnd) {
                Some(h) if h.live() => {
                    if !h.refresh() {
                        failed.push(hwnd);
                    }
                }
                _ => {} // the host is gone or has no WebView now: done
            }
        }
        self.pending = failed;
        true
    }

    /// The toggle just queued its own immediate refreshes: failed hosts
    /// land here and are retried like every other owed refresh.
    fn hold(&mut self, failed: &[isize]) {
        for &hwnd in failed {
            if !self.pending.contains(&hwnd) {
                self.pending.push(hwnd);
            }
        }
    }
}

/// The monitor under a point: (monitor, work area, DPI).
fn monitor_at(x: i32, y: i32) -> (Rect, Rect, u32) {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let r = |r: RECT| Rect::new(r.left, r.top, r.right, r.bottom);
        (r(mi.rcMonitor), r(mi.rcWork), dx.max(96))
    }
}

fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// Copies text to the clipboard as Unicode.
pub(crate) fn set_clipboard(owner: HWND, text: &str) -> bool {
    let w = wide(text);
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let ok = (|| {
            let mem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2).ok()?;
            let p = GlobalLock(mem) as *mut u16;
            if p.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            let _ = GlobalUnlock(mem);
            SetClipboardData(13 /* CF_UNICODETEXT */, Some(HANDLE(mem.0))).ok()
        })()
        .is_some();
        let _ = CloseClipboard();
        ok
    }
}

/// Running apps with a window on screen, by executable name, for the
/// Private mode picker.
fn running_apps() -> Vec<String> {
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            let out = &mut *(lp.0 as *mut Vec<u32>);
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if IsWindowVisible(hwnd).as_bool()
                && GetWindowTextLengthW(hwnd) > 0
                && ex & WS_EX_TOOLWINDOW.0 == 0
                && GetWindow(hwnd, GW_OWNER).map(|h| h.is_invalid()).unwrap_or(true)
            {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                out.push(pid);
            }
        }
        BOOL(1)
    }
    let mut pids: Vec<u32> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut pids as *mut _ as isize));
    }
    let own = unsafe { GetCurrentProcessId() };
    let skip = [
        "applicationframehost",
        "textinputhost",
        "shellexperiencehost",
        "searchhost",
        "startmenuexperiencehost",
        "lockapp",
        "heffy",
        "heffy-app",
        "heffy-brain",
        "systemsettingsbroker",
    ];
    let mut names: Vec<String> = Vec::new();
    for pid in pids {
        if pid == own {
            continue;
        }
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                continue;
            };
            let mut buf = [0u16; 520];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok() {
                let path = String::from_utf16_lossy(&buf[..len as usize]);
                let stem = std::path::Path::new(&path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let low = stem.to_lowercase();
                if !stem.is_empty()
                    && !skip.contains(&low.as_str())
                    && !names.iter().any(|n| n.eq_ignore_ascii_case(&stem))
                {
                    names.push(low);
                }
            }
            let _ = windows::Win32::Foundation::CloseHandle(h);
        }
    }
    names.sort();
    names
}

/// Windows voices for spoken replies (Settings > Time & language > Speech).
fn system_voices() -> Vec<String> {
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    let Ok(all) = SpeechSynthesizer::AllVoices() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Ok(n) = all.Size() {
        for i in 0..n {
            if let Ok(v) = all.GetAt(i) {
                if let Ok(name) = v.DisplayName() {
                    out.push(name.to_string());
                }
            }
        }
    }
    out
}

/// Settings > Privacy & security > Microphone: `allowed`, `denied` or `unknown`.
fn mic_access() -> String {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let read = |key: &str| -> Option<String> {
        let mut buf = [0u16; 32];
        let mut size = (buf.len() * 2) as u32;
        let k = HSTRING::from(key);
        let r = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &k,
                w!("Value"),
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
    };
    let base = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let all = read(base);
    let desktop = read(&format!(r"{base}\NonPackaged"));
    match (all.as_deref(), desktop.as_deref()) {
        (Some("Deny"), _) | (_, Some("Deny")) => "denied".into(),
        (None, None) => "unknown".into(),
        _ => "allowed".into(),
    }
}

impl Shell {
    /// Must run on the thread that will call [`Shell::run`] (STA).
    pub fn new(actions: Sender<UiAction>) -> Result<Shell, String> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        force_dark_menus();
        let black = HBRUSH(unsafe { GetStockObject(BLACK_BRUSH) }.0);
        register_class(w!("HeffyShellMsg"), None);
        register_class(w!("HeffyPanel"), Some(black));
        register_class(w!("HeffyWindow"), Some(black));
        TASKBAR_CREATED.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });

        let make = |class: PCWSTR, ex: WINDOW_EX_STYLE, style: WINDOW_STYLE, parent: Option<HWND>| unsafe {
            CreateWindowExW(
                ex,
                class,
                w!("Heffy"),
                style,
                0,
                0,
                0,
                0,
                parent,
                None,
                instance(),
                None,
            )
            .map_err(|e| format!("could not create a window: {e}"))
        };
        let msg_hwnd = make(
            w!("HeffyShellMsg"),
            WINDOW_EX_STYLE::default(),
            WINDOW_STYLE::default(),
            Some(HWND_MESSAGE),
        )?;
        set_role(msg_hwnd, ROLE_MSG);
        let tray_hwnd = make(w!("HeffyShellMsg"), WS_EX_TOOLWINDOW, WS_POPUP, None)?;
        set_role(tray_hwnd, ROLE_TRAY);
        // S21: lock, unlock, disconnect and connect of this session, so the
        // wake word stops listening at once (desk.rs also checks the input
        // desktop, which covers the secure desktop and a failed register).
        if let Err(e) = unsafe {
            windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(
                tray_hwnd,
                windows::Win32::System::RemoteDesktop::NOTIFY_FOR_THIS_SESSION,
            )
        } {
            eprintln!("heffy: no session notifications: {e}");
        }
        let panel = make(
            w!("HeffyPanel"),
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            WS_POPUP | WS_CLIPCHILDREN,
            None,
        )?;
        set_role(panel, ROLE_PANEL);
        set_capture_affinity(panel, false);

        let solid = std::env::var("HEFFY_SOLID").is_ok_and(|v| v == "1");
        let backdrop = style_window(panel, true, !solid);
        let devtools = page::dev_env("HEFFY_DEVTOOLS").is_some_and(|v| v == "1");

        let (talk, talk_note) = hotkeys::platform_default_talk();
        let mut shell = Shell {
            actions,
            msg_hwnd,
            tray_hwnd,
            env: None,
            env_error: None,
            hosts: vec![Host::new(PageKind::Panel, panel)],
            view: AppView::default(),
            extras: UiExtras {
                talk: hotkeys::format(&talk),
                open: hotkeys::format(&Shortcut::ALT_SHIFT_SPACE),
                talk_note,
                mic_access: "unknown".into(),
                ..Default::default()
            },
            backdrop,
            devtools,
            tray_icon: None,
            tray_listening: false,
            tray_added: false,
            tray_tip: "Heffy".into(),
            talk,
            open: Shortcut::ALT_SHIFT_SPACE,
            hook: None,
            recording: false,
            see_heffy: SeeHeffy::new(false),
            refresh: RefreshQueue::new(super::shield::affinity_epoch()),
            panel_visible: false,
            panel_hidden_at: None,
            confirm_seen: None,
            update_notice_told: false,
            panel_anchor: None,
            panel_css_height: 560.0,
            wake_pending: Arc::new(AtomicBool::new(false)),
            quitting: false,
            cleaned: false,
        };
        shell.add_tray();
        super::clicks::start();
        shell.start_environment();
        Ok(shell)
    }

    /// Wakes the UI thread so `run`'s tick closure runs soon.
    pub fn waker(&self) -> Arc<dyn Waker> {
        Arc::new(WakeHandle {
            hwnd: self.msg_hwnd.0 as isize,
            pending: self.wake_pending.clone(),
        })
    }

    /// The message loop. `tick` runs on the UI thread after every wake and
    /// at least every 100 ms. Returns when `quit` was called.
    pub fn run(&mut self, mut tick: impl FnMut(&mut Shell)) -> Result<(), String> {
        unsafe {
            SetTimer(Some(self.msg_hwnd), TIMER_TICK, 100, None);
        }
        let mut msg = MSG::default();
        let mut result = Ok(());
        while !self.quitting {
            let r = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
            if r == 0 {
                break;
            }
            if r == -1 {
                result = Err(format!(
                    "the message loop failed: {}",
                    windows::core::Error::from_thread()
                ));
                break;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            self.drain();
            if TICK_DUE.replace(false) {
                self.wake_pending.store(false, Ordering::Release);
                tick(self);
                self.drain();
                self.refresh_after_affinity();
            }
        }
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), TIMER_TICK);
        }
        self.cleanup();
        result
    }

    pub fn render(&mut self, view: &AppView) {
        if *view == self.view {
            return;
        }
        // UX-3a: a new question or a new brain error opens the closed panel
        // once, so the question is on screen and its ConfirmShown reaches the
        // controller. While the panel is already open, do not raise it again.
        let open_panel = needs_panel_for(&self.view, view) && !self.panel_visible;
        // A new question: no click made before it answers it (S14e).
        let new_question = view.confirm.as_ref().map(|c| &c.id);
        if new_question != self.view.confirm.as_ref().map(|c| &c.id) || view.settings_ask != self.view.settings_ask {
            super::clicks::reset();
        }
        self.view = view.clone();
        if view.settings.see_heffy != self.see_heffy.on() {
            let mut hosts: Vec<&mut dyn PaintHost> =
                self.hosts.iter_mut().map(|h| -> &mut dyn PaintHost { h }).collect();
            let (_, failed) = self.see_heffy.apply(
                view.settings.see_heffy,
                hosts.as_mut_slice(),
                // One shield transaction: every top-level window's affinity
                // (top-level windows only, WebView2 keeps painting the page)
                // is set before any WebView2 call, so a capture that starts
                // during the change sees the finished policy, never a mix.
                |hwnds, see| {
                    let hwnds: Vec<HWND> = hwnds.iter().map(|h| HWND(*h as *mut _)).collect();
                    super::shield::set_all(&hwnds, see);
                },
            );
            // A host that could not be refreshed is retried on the next UI
            // ticks instead of sitting undersized until the next change.
            self.refresh.hold(&failed);
        }
        self.update_tip();
        self.push_view();
        if open_panel {
            self.show_panel();
        }
        self.note_confirm_shown();
        self.note_update_notice();
    }

    /// The panel shows the updates notice now (open, its page loaded): the
    /// controller is told once per run. That decides nothing: automatic
    /// updates start only from the person's own answer.
    /// After Windows really changed a Heffy window's display affinity (a
    /// frame grab hides the windows and restores them), every live WebView2
    /// host is told to refresh its placement and bounds, so the window keeps
    /// painting instead of turning into a grey rectangle.
    fn refresh_after_affinity(&mut self) {
        let epoch = super::shield::affinity_epoch();
        let mut hosts: Vec<&mut dyn PaintHost> = self.hosts.iter_mut().map(|h| -> &mut dyn PaintHost { h }).collect();
        self.refresh.tick(epoch, hosts.as_mut_slice());
    }

    fn note_update_notice(&mut self) {
        if self.update_notice_told || !self.panel_visible || !self.hosts[0].ready || !self.view.update.notice {
            return;
        }
        self.update_notice_told = true;
        let _ = self.actions.send(UiAction::UpdateNoticeShown);
    }

    /// U3-10: the panel's card of a question became visible (the panel is
    /// open and shows it): the controller starts its settle again from now,
    /// so a Yes right after the panel opens does not count.
    fn note_confirm_shown(&mut self) {
        let id = self.view.confirm.as_ref().map(|c| c.id.clone());
        if !self.panel_visible || id.is_none() || id == self.confirm_seen {
            return;
        }
        self.confirm_seen = id.clone();
        let _ = self.actions.send(UiAction::ConfirmShown {
            id: id.unwrap_or_default(),
        });
    }

    pub fn show_panel(&mut self) {
        let anchor = self.tray_rect();
        self.show_panel_at(anchor);
    }

    pub fn hide_panel(&mut self) {
        if !self.panel_visible {
            return;
        }
        self.panel_visible = false;
        super::clicks::reset();
        self.panel_hidden_at = Some(Instant::now());
        self.confirm_seen = None;
        let hwnd = self.hosts[0].hwnd;
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        // A frame queued before this hide may still show the panel.
        super::shield::note_changed();
        if let Some(c) = &self.hosts[0].controller {
            unsafe {
                let _ = c.SetIsVisible(false);
            }
        }
    }

    pub fn show_settings(&mut self) {
        self.open_window(PageKind::Settings, None);
    }

    pub fn show_history(&mut self) {
        self.open_window(PageKind::History, None);
    }

    pub fn show_onboarding(&mut self) {
        self.open_window(PageKind::Onboarding, None);
    }

    /// Opens a page window on a tab or step (`settings` + `keys`).
    pub fn show_page(&mut self, kind: PageKind, nav: Option<&str>) {
        if kind == PageKind::Panel {
            self.show_panel();
        } else {
            self.open_window(
                kind,
                nav.map(|t| serde_json::json!({"type": "ui_nav", "to": t}).to_string()),
            );
        }
    }

    /// Watches the talk (press and release) and open-panel shortcuts with
    /// the keyboard hook, which ignores injected keys. Err names the
    /// shortcut another program holds: ours still works (the hook sees it
    /// first), and the error says what it hides.
    pub fn set_shortcuts(&mut self, talk: Shortcut, open: Shortcut) -> Result<(), String> {
        hotkeys::check_pair(&talk, &open)?;
        let mut problems: Vec<String> = Vec::new();
        if let Some(e) = hotkeys::held_elsewhere(self.msg_hwnd, &talk) {
            problems.push(format!("{} While Heffy runs, holding it talks to Heffy instead.", e));
        }
        if let Some(e) = hotkeys::held_elsewhere(self.msg_hwnd, &open) {
            problems.push(format!("{} While Heffy runs, it opens Heffy instead.", e));
        }
        if talk == Shortcut::CTRL_SPACE && hotkeys::installed_langids().iter().any(|&l| hotkeys::is_cjk_langid(l)) {
            problems.push("Ctrl+Space also switches the input method on this PC. Ctrl+Shift+Space avoids that.".into());
        }
        self.talk = talk;
        self.open = open;
        match &self.hook {
            Some(h) => {
                h.set_combo(Some(talk));
                h.set_open(Some(open));
            }
            None => match hotkeys::TalkHook::start(
                self.actions.clone(),
                self.msg_hwnd,
                WM_APP_WAKE,
                WM_APP_OPEN,
                Some(talk),
                Some(open),
            ) {
                Ok(h) => self.hook = Some(h),
                Err(e) => problems.push(format!("{e} The panel opens from the tray icon.")),
            },
        }
        self.extras.talk = hotkeys::format(&talk);
        self.extras.open = hotkeys::format(&open);
        self.extras.hook_ok = self.hook.is_some();
        if talk != Shortcut::CTRL_SHIFT_SPACE {
            self.extras.talk_note = None;
        }
        self.extras.shortcut_error = if problems.is_empty() {
            None
        } else {
            Some(problems.join(" "))
        };
        self.update_tip();
        self.push_view();
        match problems.is_empty() {
            true => Ok(()),
            false => Err(problems.join(" ")),
        }
    }

    /// A tray notification.
    pub fn notify(&mut self, title: &str, body: &str) {
        if !self.tray_added {
            return;
        }
        let mut nid = self.nid();
        nid.uFlags = NIF_INFO;
        copy_wide(&mut nid.szInfoTitle, title);
        copy_wide(&mut nid.szInfo, body);
        nid.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
        let big = icon::mark_icon(unsafe { GetSystemMetricsForDpi(SM_CXICON, GetDpiForSystem()) } as u32);
        if let Some(b) = big {
            nid.hBalloonIcon = b;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            if let Some(b) = big {
                let _ = DestroyIcon(b);
            }
        }
    }

    pub fn quit(&mut self) {
        self.quitting = true;
        unsafe {
            let _ = PostMessageW(Some(self.msg_hwnd), WM_APP_WAKE, WPARAM(0), LPARAM(0));
        }
    }

    // -----------------------------------------------------------------------

    fn update_tip(&mut self) {
        let state = match self.view.brain.state {
            BrainState::Ready => {
                if self.view.label.is_empty() {
                    "Ready".to_string()
                } else {
                    self.view.label.clone()
                }
            }
            BrainState::Starting => "Starting".into(),
            _ => "Not running".into(),
        };
        // S20: the tray follows the microphone, whatever the panel and the
        // companion show: the Drop gets a red dot while it is open for the name.
        // "Test the name" holds the microphone open too.
        let mic_for_name = self.view.wake.listening || self.view.wake_test.on;
        if mic_for_name != self.tray_listening {
            self.tray_listening = mic_for_name;
            if self.tray_added {
                let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) } as u32;
                let fresh = if self.tray_listening {
                    icon::listening_icon(size)
                } else {
                    icon::mark_icon(size)
                };
                if let Some(i) = fresh {
                    let mut nid = self.nid();
                    nid.uFlags = NIF_ICON;
                    nid.hIcon = i;
                    unsafe {
                        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
                    }
                    if let Some(old) = self.tray_icon.replace(i) {
                        unsafe {
                            let _ = DestroyIcon(old);
                        }
                    }
                }
            }
        }
        let lang = self.page_language();
        /* 026-update-glow start */
        let tip = if let Some(t) = tray_update_tip(&self.view.update) {
            super::lang::tr(lang, &t).into_owned()
        } else if self.view.wake.talk_open {
            /* 026-update-glow end */
            super::lang::tr(lang, "Heffy: Listening, just talk.").into_owned()
        } else {
            // Wake word on: the tray says the microphone is open for the name.
            super::lang::tr_tip(
                lang,
                &state,
                &self.extras.talk,
                self.view
                    .wake
                    .listening
                    .then_some(self.view.settings.wake_word.as_str()),
            )
        };
        if tip != self.tray_tip {
            self.tray_tip = tip;
            if self.tray_added {
                let mut nid = self.nid();
                nid.uFlags = NIF_TIP | NIF_SHOWTIP;
                copy_wide(&mut nid.szTip, &self.tray_tip);
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
                }
            }
        }
    }

    fn nid(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.tray_hwnd,
            uID: TRAY_UID,
            ..Default::default()
        }
    }

    fn add_tray(&mut self) {
        unsafe {
            if self.tray_added {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.nid());
                self.tray_added = false;
            }
            if let Some(i) = self.tray_icon.take() {
                let _ = DestroyIcon(i);
            }
            let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) as u32;
            self.tray_icon = if self.tray_listening {
                icon::listening_icon(size)
            } else {
                icon::mark_icon(size)
            };
            let mut nid = self.nid();
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
            nid.uCallbackMessage = WM_APP_TRAY;
            nid.hIcon = self.tray_icon.unwrap_or_default();
            copy_wide(&mut nid.szTip, &self.tray_tip);
            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
                self.tray_added = true;
            }
        }
    }

    /// The tray notification came from a person: a real click of `button`
    /// inside the tray icon, or with None a key the person pressed just now.
    fn tray_input_real(&self, button: Option<super::clicks::Button>) -> bool {
        match button {
            Some(b) => self
                .tray_rect()
                .is_some_and(|r| super::clicks::take_real_click(b, Some(&[r.left, r.top, r.right, r.bottom]))),
            None => crate::hotkeys::recent_real_key(super::clicks::MAX_AGE),
        }
    }

    fn tray_rect(&self) -> Option<Rect> {
        if !self.tray_added {
            return None;
        }
        let id = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.tray_hwnd,
            uID: TRAY_UID,
            ..Default::default()
        };
        let r = unsafe { Shell_NotifyIconGetRect(&id) }.ok()?;
        let r = Rect::new(r.left, r.top, r.right, r.bottom);
        (!r.is_empty()).then_some(r)
    }

    fn start_environment(&mut self) {
        let folder = crate::settings::local_dir().join(crate::preflight::WEBVIEW2_PROFILE_DIR);
        let _ = std::fs::create_dir_all(&folder);
        let folder = HSTRING::from(folder.as_os_str());
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            // No background traffic: no SmartScreen lookups, no component updates.
            options.set_additional_browser_arguments(
                "--disable-features=msSmartScreenProtection,msWebOOUI,msPdfOOUI --disable-background-networking --disable-component-update"
                    .into(),
            );
        }
        let options: ICoreWebView2EnvironmentOptions = options.into();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(|hr, env| {
            push(Ev::Env(match (hr, env) {
                (Ok(()), Some(e)) => Ok(e),
                (Err(e), _) => Err(e.message().to_string()),
                _ => Err("no environment".into()),
            }));
            Ok(())
        }));
        let r = unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, &options, &handler) };
        if let Err(e) = r {
            self.env_error = Some(format!(
                "Heffy needs the Microsoft Edge WebView2 Runtime, which comes with Windows 11. Install it from Microsoft and start Heffy again. ({e})"
            ));
        }
    }

    fn create_controller(&mut self, idx: usize) {
        let Some(env) = self.env.clone() else { return };
        let hwnd = self.hosts[idx].hwnd;
        let key = hwnd.0 as isize;
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, c| {
            push(Ev::Controller(
                key,
                match (hr, c) {
                    (Ok(()), Some(c)) => Ok(c),
                    (Err(e), _) => Err(e.message().to_string()),
                    _ => Err("no controller".into()),
                },
            ));
            Ok(())
        }));
        unsafe {
            if let Err(e) = env.CreateCoreWebView2Controller(hwnd, &handler) {
                eprintln!("heffy: WebView2 controller: {e}");
            }
        }
    }

    fn setup_controller(&mut self, idx: usize, c: ICoreWebView2Controller) -> windows::core::Result<()> {
        let hwnd = self.hosts[idx].hwnd;
        let kind = self.hosts[idx].kind;
        let key = hwnd.0 as isize;
        unsafe {
            if let Ok(c2) = c.cast::<ICoreWebView2Controller2>() {
                let bg = if self.backdrop {
                    COREWEBVIEW2_COLOR { A: 0, R: 0, G: 0, B: 0 }
                } else if apps_dark() {
                    COREWEBVIEW2_COLOR {
                        A: 255,
                        R: 0x20,
                        G: 0x20,
                        B: 0x23,
                    }
                } else {
                    COREWEBVIEW2_COLOR {
                        A: 255,
                        R: 0xF1,
                        G: 0xF2,
                        B: 0xF4,
                    }
                };
                let _ = c2.SetDefaultBackgroundColor(bg);
            }
            c.SetBounds(client_rect(hwnd))?;
            let wv = c.CoreWebView2()?;
            let s = wv.Settings()?;
            s.SetAreDefaultContextMenusEnabled(self.devtools)?;
            s.SetAreDevToolsEnabled(self.devtools)?;
            s.SetIsZoomControlEnabled(false)?;
            s.SetIsStatusBarEnabled(false)?;
            s.SetAreDefaultScriptDialogsEnabled(false)?;
            s.SetIsBuiltInErrorPageEnabled(false)?;
            s.SetAreHostObjectsAllowed(false)?;
            if let Ok(s3) = s.cast::<ICoreWebView2Settings3>() {
                let _ = s3.SetAreBrowserAcceleratorKeysEnabled(self.devtools);
            }
            if let Ok(s4) = s.cast::<ICoreWebView2Settings4>() {
                let _ = s4.SetIsPasswordAutosaveEnabled(false);
                let _ = s4.SetIsGeneralAutofillEnabled(false);
            }
            if let Ok(s5) = s.cast::<ICoreWebView2Settings5>() {
                let _ = s5.SetIsPinchZoomEnabled(false);
            }
            if let Ok(s6) = s.cast::<ICoreWebView2Settings6>() {
                let _ = s6.SetIsSwipeNavigationEnabled(false);
            }
            // Nothing dropped on the window navigates it (a link dragged in
            // would otherwise load in place of the page).
            if let Ok(c4) = c.cast::<ICoreWebView2Controller4>() {
                let _ = c4.SetAllowExternalDrop(false);
            }
            // The page we load is the only document: its URI, once known.
            let ours: Arc<std::sync::Mutex<Option<String>>> = Arc::default();
            let mut token = 0i64;
            let ours_msg = ours.clone();
            wv.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut s = PWSTR::null();
                        let source = if args.Source(&mut s).is_ok() {
                            take_pwstr(s)
                        } else {
                            String::new()
                        };
                        let mut p = PWSTR::null();
                        if args.WebMessageAsJson(&mut p).is_ok() {
                            let json = take_pwstr(p);
                            let ok = ours_msg
                                .lock()
                                .ok()
                                .and_then(|o| o.clone())
                                .is_some_and(|o| page::same_source(&o, &source));
                            push(if ok {
                                Ev::Message(key, json)
                            } else {
                                Ev::Foreign(key, source)
                            });
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            // Only the page we load: the first navigation (NavigateToString
            // below) and nothing after it. No links, form posts, drops,
            // reloads or data: URIs.
            wv.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut p = PWSTR::null();
                        let uri = if args.Uri(&mut p).is_ok() {
                            take_pwstr(p)
                        } else {
                            String::new()
                        };
                        let allow = match ours.lock() {
                            Ok(mut o) => page::first_navigation(&mut o, &uri),
                            Err(_) => false,
                        };
                        if page::dev_env("HEFFY_UI_DEBUG").is_some() {
                            eprintln!(
                                "heffy: navigation {} {}",
                                if allow { "allowed" } else { "refused" },
                                uri.chars().take(40).collect::<String>()
                            );
                        }
                        if !allow {
                            let _ = args.SetCancel(true);
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            wv.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        let _ = args.SetHandled(true);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            if let Ok(wv2) = wv.cast::<ICoreWebView2_2>() {
                let _ = wv2; // (no resources are requested: the CSP blocks them)
            }
            wv.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                    push(Ev::Crashed(key));
                    Ok(())
                })),
                &mut token,
            )?;
            if kind == PageKind::Panel {
                // Esc is handled by the page; Alt+F4 by WM_CLOSE.
                c.SetIsVisible(self.panel_visible)?;
            }
            let lang = self.page_language();
            self.hosts[idx].lang = lang;
            let html = HSTRING::from(page::html_for(kind, &page::nonce(), self.backdrop, lang));
            wv.NavigateToString(&html)?;
            self.hosts[idx].webview = Some(wv);
        }
        CONTROLLERS.with(|m| m.borrow_mut().push((key, c.clone())));
        self.hosts[idx].controller = Some(c);
        Ok(())
    }

    fn host_index(&self, key: isize) -> Option<usize> {
        self.hosts.iter().position(|h| h.hwnd.0 as isize == key)
    }

    fn drain(&mut self) {
        while let Some(ev) = pop() {
            self.handle(ev);
        }
    }

    fn handle(&mut self, ev: Ev) {
        if page::dev_env("HEFFY_UI_DEBUG").is_some() {
            eprintln!("heffy: event {}", ev.name());
        }
        match ev {
            // S14e: the tray answers a person, not a program's SendInput.
            Ev::TrayClick if self.tray_input_real(Some(super::clicks::Button::Left)) => self.toggle_panel(true),
            Ev::TrayKey if self.tray_input_real(None) => self.toggle_panel(true),
            Ev::TrayMenu if self.tray_input_real(Some(super::clicks::Button::Right)) || self.tray_input_real(None) => {
                self.tray_menu()
            }
            Ev::TrayClick | Ev::TrayKey | Ev::TrayMenu => {
                eprintln!("heffy: the tray icon ignored input a program posted");
            }
            Ev::TrayRecreate => self.add_tray(),
            Ev::OpenKey => {
                if !self.panel_visible {
                    let _ = self.actions.send(UiAction::OpenPanel);
                }
                self.toggle_panel(false);
            }
            Ev::Deactivated => {
                if self.panel_visible {
                    self.hide_panel();
                    let _ = self.actions.send(UiAction::HidePanel);
                }
            }
            Ev::Close(key) => {
                if let Some(i) = self.host_index(key) {
                    self.close_host(i);
                }
            }
            Ev::Env(Ok(env)) => {
                self.env = Some(env);
                for i in 0..self.hosts.len() {
                    if self.hosts[i].controller.is_none() {
                        self.create_controller(i);
                    }
                }
            }
            Ev::Env(Err(e)) => {
                self.env_error = Some(format!("WebView2 could not start: {e}"));
                eprintln!("heffy: {}", self.env_error.as_deref().unwrap_or(""));
            }
            Ev::Controller(key, r) => match (self.host_index(key), r) {
                (Some(i), Ok(c)) => {
                    if let Err(e) = self.setup_controller(i, c) {
                        eprintln!("heffy: WebView2 setup: {e}");
                    }
                }
                (None, Ok(c)) => unsafe {
                    let _ = c.Close();
                },
                (_, Err(e)) => eprintln!("heffy: WebView2 controller: {e}"),
            },
            Ev::Message(key, json) => {
                if let Some(i) = self.host_index(key) {
                    self.on_page(i, &json);
                }
            }
            Ev::Foreign(_, source) => {
                eprintln!(
                    "heffy: ignored a message from {}",
                    source.chars().take(60).collect::<String>()
                );
            }
            Ev::Crashed(key) => {
                // The page's renderer died: start it over in the same window.
                if let Some(i) = self.host_index(key) {
                    self.drop_controller(i);
                    self.hosts[i].ready = false;
                    self.hosts[i].painted = false;
                    self.hosts[i].sent.clear();
                    self.create_controller(i);
                }
            }
        }
    }

    fn on_page(&mut self, i: usize, json: &str) {
        let kind = self.hosts[i].kind;
        if page::dev_env("HEFFY_UI_DEBUG").is_some() {
            eprintln!(
                "heffy: {} page -> {}",
                kind.name(),
                json.chars().take(160).collect::<String>()
            );
        }
        match page::parse_message(json) {
            PageMsg::Ready => {
                self.hosts[i].ready = true;
                self.hosts[i].sent.clear();
                self.push_view();
                if let Some(nav) = self.hosts[i].nav.take() {
                    self.post(i, &nav);
                }
                if kind == PageKind::Panel && self.panel_visible {
                    self.post(i, r#"{"type":"ui_shown"}"#);
                }
            }
            PageMsg::Size(h) if kind == PageKind::Panel => {
                let h = h.clamp(120.0, 4000.0);
                if (h - self.panel_css_height).abs() >= 0.5 {
                    self.panel_css_height = h;
                    if self.panel_visible {
                        self.place_panel(false);
                    }
                }
                if !self.hosts[i].painted {
                    self.hosts[i].painted = true;
                }
            }
            PageMsg::Size(_) => {}
            PageMsg::Record(on) => self.set_recording(on),
            PageMsg::Copy(text) => {
                set_clipboard(self.msg_hwnd, &text);
            }
            PageMsg::OpenUrl(url) => {
                if page::allowed_url(&url) {
                    let u = HSTRING::from(url);
                    unsafe {
                        ShellExecuteW(None, w!("open"), &u, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
                    }
                }
            }
            PageMsg::OpenLicences => {
                // The installed text file (Notepad), or the same file on
                // GitHub for a build that is not installed.
                let target = match std::env::current_exe().ok().and_then(|e| page::licences_file(&e)) {
                    Some(file) => HSTRING::from(file.as_os_str()),
                    None => HSTRING::from(page::LICENCES_URL),
                };
                unsafe {
                    ShellExecuteW(None, w!("open"), &target, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
                }
            }
            PageMsg::OpenFolder => {
                // "Open folder" under "Saved to <path>" (026-L6): only the
                // folder of the zip the last export wrote, never a path the
                // page named.
                let folder = std::path::Path::new(&self.view.diag.path)
                    .parent()
                    .filter(|d| d.is_dir())
                    .map(|d| HSTRING::from(d.as_os_str()));
                if let Some(f) = folder {
                    unsafe {
                        ShellExecuteW(None, w!("open"), &f, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
                    }
                }
            }
            PageMsg::Close => {
                if kind == PageKind::Panel {
                    self.hide_panel();
                } else {
                    self.close_host(i);
                }
            }
            PageMsg::RefreshApps => {
                self.extras.apps = running_apps();
                self.push_view();
            }
            PageMsg::Companion(id) => {
                // The pages that draw companions get a built-in one's
                // drawings; an unknown id gets nothing.
                if matches!(kind, PageKind::Settings | PageKind::Onboarding) {
                    if let Some(m) = crate::companion::art_message(&id) {
                        self.post(i, &m);
                    }
                }
            }
            PageMsg::Pose(name) => {
                // The plane's poses: the setup, Settings and the panel's
                // "no brain" line draw them; a name the build lacks gets nothing.
                if let Some(m) = crate::companion::pose_message(&name) {
                    self.post(i, &m);
                }
            }
            // Only the shell says the panel showed the updates notice
            // (note_update_notice); it decides nothing either way.
            PageMsg::Action(UiAction::UpdateNoticeShown) => {}
            PageMsg::Action(mut a) => {
                if let UiAction::ConfirmReply { id, injected, .. } = &mut a {
                    // Only the panel shows the request, only for the request
                    // it shows, and only a click from the mouse (not
                    // SendInput) answers it there.
                    let shown = self.view.confirm.as_ref().is_some_and(|c| c.id == *id);
                    if kind != PageKind::Panel
                        || !self.panel_visible
                        || !shown
                        || !panel_click(self.hosts[i].hwnd, json)
                    {
                        *injected = true;
                    }
                }
                if let UiAction::BackgroundHint { id, injected, .. } = &mut a {
                    let shown = self.view.background_hint.as_ref() == Some(id);
                    if kind != PageKind::Panel
                        || !self.panel_visible
                        || !shown
                        || !panel_click(self.hosts[i].hwnd, json)
                    {
                        *injected = true;
                    }
                }
                if let UiAction::RunForReal { task_id, injected } = &mut a {
                    // "Do it for real" switches to Background and runs the
                    // request again: the same rule as a question's Yes. The
                    // panel shows that result, and one real click on it.
                    let shown = self.view.dry_run.as_ref().is_some_and(|d| d.task_id == *task_id);
                    if kind != PageKind::Panel
                        || !self.panel_visible
                        || !shown
                        || !panel_click(self.hosts[i].hwnd, json)
                    {
                        *injected = true;
                    }
                }
                if let UiAction::WorkIn { task_id, injected } = &mut a {
                    // "Work in <app>" picks the app the launch step opened
                    // for Background: the same rule as a question's Yes.
                    let shown = self
                        .view
                        .opened
                        .as_ref()
                        .is_some_and(|d| d.task_id == *task_id && d.button.is_some());
                    if kind != PageKind::Panel
                        || !self.panel_visible
                        || !shown
                        || !panel_click(self.hosts[i].hwnd, json)
                    {
                        *injected = true;
                    }
                }
                if let UiAction::WakeTestStart { injected } = &mut a {
                    // "Test the name" opens the microphone: the same rule as
                    // a question's Yes, in the visible panel or the Settings
                    // window, while the page offers the test.
                    let shown =
                        self.view.wake_test.available && !self.view.wake_test.on && !self.view.wake_test.starting;
                    let here = match kind {
                        PageKind::Panel => self.panel_visible,
                        PageKind::Settings => true,
                        _ => false,
                    };
                    if !here || !shown || !panel_click(self.hosts[i].hwnd, json) {
                        *injected = true;
                    }
                }
                if let UiAction::UpdateNotice { injected, .. } = &mut a {
                    // The first-check notice opts into network checks: the
                    // same rule as a question's Yes, in the visible panel,
                    // while it shows the notice.
                    if kind != PageKind::Panel
                        || !self.panel_visible
                        || !self.view.update.notice
                        || !panel_click(self.hosts[i].hwnd, json)
                    {
                        *injected = true;
                    }
                }
                if let UiAction::RepairHomeAccess { injected } = &mut a {
                    if kind != PageKind::Panel
                        || !self.panel_visible
                        || self.view.brain.state != BrainState::HomeAccessDenied
                        || !panel_click(self.hosts[i].hwnd, json)
                    {
                        *injected = true;
                    }
                }
                if let UiAction::CheckUpdates { injected } = &mut a {
                    // "Check now" reaches the network and can stage an update:
                    // the same rule as a question's Yes, in the Settings window
                    // (or the panel, if a page offers it there).
                    let here = match kind {
                        PageKind::Panel => self.panel_visible,
                        PageKind::Settings => true,
                        _ => false,
                    };
                    if !here || !panel_click(self.hosts[i].hwnd, json) {
                        *injected = true;
                    }
                }
                if let UiAction::RestartToUpdate { injected } = &mut a {
                    // "Restart" starts the installer: the same rule as a
                    // question's Yes, in the visible panel or the Settings
                    // window, while an update is waiting.
                    let shown = self.view.update.phase == "ready";
                    let here = match kind {
                        PageKind::Panel => self.panel_visible,
                        PageKind::Settings => true,
                        _ => false,
                    };
                    if !here || !shown || !panel_click(self.hosts[i].hwnd, json) {
                        *injected = true;
                    }
                }
                if let UiAction::RepairInstallation { injected } = &mut a {
                    // "Repair installation" can start the installer: the same
                    // native click check as Restart, in the Settings window,
                    // while the repair button is offered there.
                    let shown = self.view.update.repair;
                    if kind != PageKind::Settings || !shown || !panel_click(self.hosts[i].hwnd, json) {
                        *injected = true;
                    }
                }
                if let UiAction::Quit { injected } = &mut a {
                    // Quit installs a downloaded update: only a real click on
                    // the panel's Quit counts for that; Quit itself always works.
                    if kind != PageKind::Panel || !self.panel_visible || !panel_click(self.hosts[i].hwnd, json) {
                        *injected = true;
                    }
                }
                if let UiAction::SettingsAnswer { injected, .. } = &mut a {
                    // U3-2: the same rule for "keep the file's settings?":
                    // the panel shows it, and one real click answers.
                    let shown = self.view.settings_ask.is_some();
                    if kind != PageKind::Panel
                        || !self.panel_visible
                        || !shown
                        || !panel_click(self.hosts[i].hwnd, json)
                    {
                        *injected = true;
                    }
                }
                self.local(&a);
                let _ = self.actions.send(a);
            }
            PageMsg::Painted => {
                self.hosts[i].painted = true;
                if self.hosts[i].show_when_painted {
                    self.hosts[i].show_when_painted = false;
                    self.reveal(i);
                }
            }
            PageMsg::Error(e) => eprintln!("heffy: {} page: {e}", kind.name()),
            PageMsg::Unknown(s) => eprintln!("heffy: the page sent something unknown: {s}"),
        }
    }

    /// What the shell does itself with an action, before the controller
    /// sees it: windows open and close here, so the controller only has to
    /// keep state.
    fn local(&mut self, a: &UiAction) {
        match a {
            UiAction::Ask { .. } | UiAction::InsertAnswer | UiAction::HidePanel => self.hide_panel(),
            UiAction::OpenPanel => self.show_panel(),
            UiAction::OpenSettings => {
                self.hide_panel();
                self.show_settings();
            }
            UiAction::OpenSettingsAt { tab } => {
                self.hide_panel();
                self.show_page(PageKind::Settings, Some(tab.as_str()));
            }
            UiAction::OpenHistory => {
                self.hide_panel();
                self.show_history();
            }
            UiAction::OpenOnboarding => {
                self.hide_panel();
                self.show_onboarding();
            }
            UiAction::OpenConnect => {
                self.hide_panel();
                self.show_page(PageKind::Onboarding, Some("connect"));
            }
            UiAction::CopyAnswer => {
                if let Some(t) = self.view.answer.clone() {
                    set_clipboard(self.msg_hwnd, &t);
                }
            }
            UiAction::FinishOnboarding => {
                if let Some(i) = self.hosts.iter().position(|h| h.kind == PageKind::Onboarding) {
                    self.close_host(i);
                }
            }
            _ => {}
        }
    }

    /// While a shortcut is recorded, the hook lets every key through.
    fn set_recording(&mut self, on: bool) {
        self.recording = on;
        if let Some(h) = &self.hook {
            h.set_paused(on);
        }
    }

    fn post(&self, i: usize, json: &str) {
        if let Some(wv) = &self.hosts[i].webview {
            let s = HSTRING::from(json);
            unsafe {
                let _ = wv.PostWebMessageAsJson(&s);
            }
        }
    }

    fn push_view(&mut self) {
        self.reload_for_language();
        let json = page::view_message(&self.view, &self.extras);
        for i in 0..self.hosts.len() {
            if self.hosts[i].ready && self.hosts[i].sent != json {
                self.post(i, &json);
                self.hosts[i].sent = json.clone();
            }
        }
    }

    /// The language a page is built in: the person's choice, or the Windows
    /// display language when it is `auto`. `resolve` is the only place that
    /// decides; a page never does.
    fn page_language(&self) -> &'static str {
        super::lang::resolve(&self.view.settings.ui_language, super::lang::os_langid())
    }

    /// A window loaded in another language than the settings now say is
    /// rebuilt the way a crashed page is. It cannot loop: the page's
    /// `ui_ready` calls `push_view` again, and by then `host.lang == want`.
    /// A host whose controller does not exist yet is skipped; it gets the
    /// right language when it is built.
    fn reload_for_language(&mut self) {
        let want = self.page_language();
        for i in 0..self.hosts.len() {
            if self.hosts[i].controller.is_some() && self.hosts[i].lang != want {
                self.drop_controller(i);
                self.hosts[i].ready = false;
                self.hosts[i].painted = false;
                self.hosts[i].sent.clear();
                self.create_controller(i);
            }
        }
    }

    fn toggle_panel(&mut self, from_tray: bool) {
        if self.panel_visible {
            self.hide_panel();
            return;
        }
        // The click on the tray icon that took focus from the panel hid it a
        // moment ago: that click meant "close".
        if from_tray
            && self
                .panel_hidden_at
                .is_some_and(|t| t.elapsed() < Duration::from_millis(300))
        {
            return;
        }
        let anchor = self.tray_rect();
        let anchor = if from_tray {
            anchor
        } else {
            // By shortcut: next to the tray when it is on the monitor in use.
            let (cx, cy) = cursor();
            let (mon, _, _) = monitor_at(cx, cy);
            anchor.filter(|a| {
                let (x, y) = a.center();
                mon.contains(x, y)
            })
        };
        self.show_panel_at(anchor);
    }

    fn show_panel_at(&mut self, anchor: Option<Rect>) {
        if let Some(e) = &self.env_error {
            fatal(e);
            return;
        }
        self.panel_anchor = anchor;
        let was = self.panel_visible;
        self.panel_visible = true;
        self.place_panel(true);
        let hwnd = self.hosts[0].hwnd;
        unsafe {
            if let Some(c) = &self.hosts[0].controller {
                let _ = c.SetIsVisible(true);
            }
            let _ = ShowWindow(hwnd, SW_SHOW);
            if !was {
                // The panel appeared between frames: a frame from before it
                // is not a picture of what the user sees now.
                super::shield::note_changed();
            }
            let _ = SetForegroundWindow(hwnd);
            if let Some(c) = &self.hosts[0].controller {
                let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        }
        if !was && self.hosts[0].ready {
            self.post(0, r#"{"type":"ui_shown"}"#);
        }
        self.note_confirm_shown();
        self.note_update_notice();
    }

    fn place_panel(&mut self, raise: bool) {
        let point = match self.panel_anchor {
            Some(a) => a.center(),
            None => cursor(),
        };
        let (mon, work, dpi) = monitor_at(point.0, point.1);
        let anchor = self.panel_anchor.filter(|a| {
            let (x, y) = a.center();
            mon.contains(x, y)
        });
        let w = geom::scale(PANEL_WIDTH, dpi);
        let h = geom::scale(self.panel_css_height, dpi);
        let (x, y, h) = geom::place_panel(w, h, anchor, mon, work, geom::scale(PANEL_GAP, dpi));
        let flags = if raise {
            SWP_NOACTIVATE
        } else {
            SWP_NOACTIVATE | SWP_NOZORDER
        };
        unsafe {
            let _ = SetWindowPos(self.hosts[0].hwnd, Some(HWND_TOPMOST), x, y, w, h, flags);
        }
    }

    fn open_window(&mut self, kind: PageKind, nav: Option<String>) {
        if matches!(kind, PageKind::Settings | PageKind::Onboarding) {
            self.extras.apps = running_apps();
            self.extras.mic_access = mic_access();
            if self.extras.voices.is_empty() {
                self.extras.voices = system_voices();
            }
        }
        if let Some(i) = self.hosts.iter().position(|h| h.kind == kind) {
            let hwnd = self.hosts[i].hwnd;
            if let Some(nav) = nav {
                if self.hosts[i].ready {
                    self.post(i, &nav);
                } else {
                    self.hosts[i].nav = Some(nav);
                }
            }
            unsafe {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
            }
            self.push_view();
            return;
        }
        if let Some(e) = &self.env_error {
            fatal(e);
            return;
        }
        let (w, h, minw, minh, resizable) = match kind {
            PageKind::Settings => (940, 660, 760, 480, true),
            PageKind::History => (880, 600, 640, 420, true),
            _ => (760, 680, 760, 680, false),
        };
        let (cx, cy) = cursor();
        let (_, work, dpi) = monitor_at(cx, cy);
        let style = if resizable {
            WS_OVERLAPPEDWINDOW
        } else {
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX
        };
        let mut r = RECT {
            left: 0,
            top: 0,
            right: geom::scale(w as f64, dpi),
            bottom: geom::scale(h as f64, dpi),
        };
        unsafe {
            let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE::default(), dpi);
        }
        let (ww, wh) = (
            (r.right - r.left).min(work.width()),
            (r.bottom - r.top).min(work.height()),
        );
        let x = work.left + (work.width() - ww) / 2;
        let y = work.top + (work.height() - wh) / 2;
        let title = HSTRING::from(kind.title());
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("HeffyWindow"),
                &title,
                style | WS_CLIPCHILDREN,
                x,
                y,
                ww,
                wh,
                None,
                None,
                instance(),
                None,
            )
        };
        let Ok(hwnd) = hwnd else { return };
        set_role(hwnd, ROLE_WINDOW);
        set_capture_affinity(hwnd, self.see_heffy.on());
        MIN_SIZE.with(|m| m.borrow_mut().push((hwnd.0 as isize, (minw, minh))));
        let solid = std::env::var("HEFFY_SOLID").is_ok_and(|v| v == "1");
        style_window(hwnd, false, !solid && self.backdrop);
        let mut host = Host::new(kind, hwnd);
        host.show_when_painted = true;
        host.nav = nav;
        self.hosts.push(host);
        let i = self.hosts.len() - 1;
        if self.env.is_some() {
            self.create_controller(i);
        }
    }

    /// Shows a window whose page has drawn.
    fn reveal(&mut self, i: usize) {
        let hwnd = self.hosts[i].hwnd;
        unsafe {
            let was_visible = IsWindowVisible(hwnd).as_bool();
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            if !was_visible {
                // The window appeared between frames: do not send a frame
                // composed before it appeared as the current picture.
                super::shield::note_changed();
            }
            // A controller made in a hidden window starts occluded: wake it.
            if let Some(c) = &self.hosts[i].controller {
                let _ = c.SetBounds(client_rect(hwnd));
                let _ = c.SetIsVisible(true);
                let _ = c.NotifyParentWindowPositionChanged();
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }

    fn drop_controller(&mut self, i: usize) {
        let key = self.hosts[i].hwnd.0 as isize;
        CONTROLLERS.with(|m| m.borrow_mut().retain(|(h, _)| *h != key));
        self.hosts[i].webview = None;
        if let Some(c) = self.hosts[i].controller.take() {
            unsafe {
                let _ = c.Close();
            }
        }
    }

    fn close_host(&mut self, i: usize) {
        if self.hosts[i].kind == PageKind::Panel {
            self.hide_panel();
            return;
        }
        if self.recording {
            self.set_recording(false);
        }
        if self.hosts[i].kind == PageKind::Settings && (self.view.wake_test.on || self.view.wake_test.starting) {
            // The test lives in Settings: closing the window closes its microphone.
            let _ = self.actions.send(UiAction::WakeTestStop);
        }
        self.drop_controller(i);
        let host = self.hosts.remove(i);
        let key = host.hwnd.0 as isize;
        MIN_SIZE.with(|m| m.borrow_mut().retain(|(h, _)| *h != key));
        let was_visible = unsafe { IsWindowVisible(host.hwnd).as_bool() };
        unsafe {
            let _ = DestroyWindow(host.hwnd);
        }
        if was_visible {
            // The window disappeared between frames: a frame from before
            // the close may still show it.
            super::shield::note_changed();
        }
        // Forget only after DestroyWindow: a grab that starts while the
        // window is closing must still try to hide it. If DestroyWindow
        // failed and the HWND still exists, the shield keeps it until gone.
        super::shield::forget(key);
    }

    fn tray_menu(&mut self) {
        self.hide_panel();
        let items = tray_items(&self.view);
        let lang = self.page_language();
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            for item in &items {
                match item {
                    TrayItem::Status(text) => {
                        // A normal (not greyed) line: it says what Heffy is
                        // doing today, so it stays readable.
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING | MF_DISABLED,
                            0,
                            &HSTRING::from(super::lang::tr(lang, text.as_str()).as_ref()),
                        );
                    }
                    TrayItem::Separator => {
                        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                    }
                    TrayItem::Fix(text) => {
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            MENU_FIX,
                            &HSTRING::from(super::lang::tr(lang, text.as_str()).as_ref()),
                        );
                    }
                    TrayItem::Answer => {
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            MENU_ANSWER,
                            &HSTRING::from(super::lang::tr(lang, "Answer the question...").as_ref()),
                        );
                    }
                    TrayItem::Stop => {
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            MENU_STOP,
                            &HSTRING::from(super::lang::tr(lang, "Stop").as_ref()),
                        );
                    }
                    TrayItem::Open => {
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            MENU_OPEN,
                            &HSTRING::from(super::lang::tr(lang, "Open Heffy").as_ref()),
                        );
                    }
                    TrayItem::Settings => {
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            MENU_SETTINGS,
                            &HSTRING::from(super::lang::tr(lang, "Settings...").as_ref()),
                        );
                    }
                    TrayItem::History => {
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            MENU_HISTORY,
                            &HSTRING::from(super::lang::tr(lang, "History...").as_ref()),
                        );
                    }
                    TrayItem::Update { label, enabled } => {
                        let _ = AppendMenuW(
                            menu,
                            if *enabled { MF_STRING } else { MF_STRING | MF_GRAYED },
                            MENU_UPDATE,
                            &HSTRING::from(super::lang::tr(lang, label.as_str()).as_ref()),
                        );
                    }
                    TrayItem::Quit => {
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            MENU_QUIT,
                            &HSTRING::from(super::lang::tr(lang, "Quit Heffy").as_ref()),
                        );
                    }
                }
            }
            let _ = SetMenuDefaultItem(menu, MENU_OPEN as u32, 0);
            let (x, y) = cursor();
            let _ = SetForegroundWindow(self.tray_hwnd);
            // G2: Quit installs a downloaded update, so only input from after
            // the menu opened counts for it: forget every click so far (the
            // panel being closed does not do that) and note the time.
            super::clicks::reset();
            MENU_ITEMS.with_borrow_mut(Vec::clear);
            let opened = Instant::now();
            let guard = super::shield::tray_menu();
            let cmd = TrackPopupMenuEx(
                menu,
                (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RIGHTALIGN).0,
                x,
                y,
                self.tray_hwnd,
                None,
            );
            let _ = PostMessageW(Some(self.tray_hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            drop(guard);
            // Did a person pick the item they got: a click on its rectangle or a
            // real Enter or Q since the menu opened (the menu was the only
            // thing that could take a key meanwhile).
            let since = opened.elapsed().as_secs_f64().min(super::clicks::MAX_AGE);
            let chosen = cmd.0 as usize;
            let rect = MENU_ITEMS.with_borrow(|v| v.iter().find(|(i, _)| *i == chosen).map(|(_, r)| *r));
            let real = (chosen == MENU_QUIT || chosen == MENU_UPDATE)
                && tray_pick_is_real(rect, crate::hotkeys::take_real_confirm_key(since), |b, area| {
                    super::clicks::take_real_click(b, Some(area))
                });
            match chosen {
                MENU_FIX | MENU_ANSWER => {
                    // The panel shows the error card or the question, with
                    // the buttons that answer it.
                    let _ = self.actions.send(UiAction::OpenPanel);
                    self.show_panel();
                }
                MENU_STOP => {
                    let _ = self.actions.send(UiAction::Stop);
                }
                MENU_OPEN => {
                    let _ = self.actions.send(UiAction::OpenPanel);
                    self.show_panel();
                }
                MENU_SETTINGS => {
                    let _ = self.actions.send(UiAction::OpenSettings);
                    self.show_settings();
                }
                MENU_HISTORY => {
                    let _ = self.actions.send(UiAction::OpenHistory);
                    self.show_history();
                }
                MENU_UPDATE if self.view.update.phase == "ready" => {
                    // The panel's card asks; the tray never restarts by itself.
                    let _ = self.actions.send(UiAction::OpenPanel);
                    self.show_panel();
                }
                MENU_UPDATE => {
                    let _ = self.actions.send(UiAction::CheckUpdates { injected: !real });
                    let _ = self.actions.send(UiAction::OpenSettings);
                    self.show_page(PageKind::Settings, Some("system:updates"));
                }
                MENU_QUIT => {
                    // Quit installs a downloaded update, so it must be the
                    // person's own pick (see `real` above).
                    let _ = self.actions.send(UiAction::Quit { injected: !real });
                }
                _ => {}
            }
        }
    }

    fn cleanup(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        super::clicks::stop();
        if let Some(mut h) = self.hook.take() {
            h.stop();
        }
        unsafe {
            let _ = windows::Win32::System::RemoteDesktop::WTSUnRegisterSessionNotification(self.tray_hwnd);
            if self.tray_added {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.nid());
                self.tray_added = false;
            }
            if let Some(i) = self.tray_icon.take() {
                let _ = DestroyIcon(i);
            }
        }
        while self.hosts.len() > 1 {
            let i = self.hosts.len() - 1;
            self.close_host(i);
        }
        self.drop_controller(0);
        let panel = self.hosts[0].hwnd;
        let was_visible = unsafe { IsWindowVisible(panel).as_bool() };
        unsafe {
            let _ = DestroyWindow(panel);
            let _ = DestroyWindow(self.tray_hwnd);
            let _ = DestroyWindow(self.msg_hwnd);
        }
        if was_visible {
            super::shield::note_changed();
        }
        super::shield::forget(panel.0 as isize);
    }

    /// The panel window (for UI automation in tests and the demo).
    pub fn panel_hwnd(&self) -> isize {
        self.hosts[0].hwnd.0 as isize
    }

    pub fn panel_visible(&self) -> bool {
        self.panel_visible
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.cleanup();
    }
}

impl Host {
    fn new(kind: PageKind, hwnd: HWND) -> Host {
        Host {
            kind,
            hwnd,
            controller: None,
            webview: None,
            lang: "en",
            ready: false,
            painted: false,
            sent: String::new(),
            show_when_painted: false,
            nav: None,
        }
    }
}

/// Shows a fatal start-up error to someone who has no console.
pub fn fatal(message: &str) {
    eprintln!("heffy: {message}");
    let text = HSTRING::from(message);
    unsafe {
        MessageBoxW(None, &text, w!("Heffy"), MB_ICONERROR | MB_OK | MB_SETFOREGROUND);
    }
}

/// One item of the tray menu, from the view alone so the tests can pin it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TrayItem {
    /// The state line at the top: a dot and words, not greyed.
    Status(String),
    Separator,
    /// The way out of "Heffy cannot think": opens the panel's card with the fix.
    Fix(String),
    /// A confirmation or the safety-settings question waits for a person.
    Answer,
    /// A talk, a task or a live session can be stopped now.
    Stop,
    Open,
    Settings,
    History,
    Update {
        label: String,
        enabled: bool,
    },
    Quit,
}

/// The tray menu's status line: what Heffy is doing now, in plain words.
pub(super) fn tray_status(v: &AppView) -> String {
    let word = if v.cant_think.is_some() {
        "The brain isn't running".to_string()
    } else if v.confirm.is_some() || v.settings_ask.is_some() {
        "Waiting for you".to_string()
    } else if v.listening {
        "Listening".to_string()
    } else {
        match v.brain.state {
            BrainState::Ready if v.label.trim().is_empty() => "Ready".to_string(),
            BrainState::Ready => v.label.clone(),
            BrainState::Starting => "Starting the brain".to_string(),
            _ => "The brain isn't running".to_string(),
        }
    };
    format!("\u{25cf} {word}")
}

/// Whether Stop makes sense now: Heffy is listening, has a task or a live
/// session, or a label says it is thinking or working.
fn tray_can_stop(v: &AppView) -> bool {
    v.listening
        || v.task.is_some()
        || v.live_on
        || matches!(
            v.buddy,
            BuddyState::Listening | BuddyState::Thinking | BuddyState::Working
        )
        || matches!(v.label.as_str(), "Listening" | "Thinking" | "Working")
}

/// The updates item is shown only while something is actually happening or
/// an update waits; an idle "Check for updates..." lives in Settings.
fn tray_update_visible(u: &UpdateView) -> bool {
    update_glow(u).is_some()
        || u.error
        || matches!(
            u.phase.as_str(),
            "checking" | "verifying" | "downloading" | "ready" | "installing"
        )
}

/* 026-update-glow start */
/// The newer version the person should notice, and whether it is downloaded
/// and ready: a download in progress or ready, or a newer release this copy
/// only reports. Never for an error alone and never while Heffy runs as
/// administrator.
fn update_glow(u: &UpdateView) -> Option<(&str, bool)> {
    if u.admin {
        return None;
    }
    let ready = u.phase == "ready";
    if matches!(u.phase.as_str(), "downloading" | "verifying" | "ready") && !u.version.is_empty() {
        return Some((u.version.as_str(), ready));
    }
    if u.phase == "idle" && !u.available.is_empty() {
        return Some((u.available.as_str(), false));
    }
    None
}

/// The tray tooltip while a new version is available, `None` otherwise.
pub(super) fn tray_update_tip(u: &UpdateView) -> Option<String> {
    update_glow(u).map(|(version, ready)| {
        if ready {
            format!("Heffy \u{2013} update {version} ready")
        } else {
            format!("Heffy \u{2013} version {version} is out")
        }
    })
}
/* 026-update-glow end */

/// The tray menu's items in order: status, what needs an answer now (fix,
/// question, Stop), then the everyday items that are current, then Quit.
pub(super) fn tray_items(v: &AppView) -> Vec<TrayItem> {
    let mut items = vec![TrayItem::Status(tray_status(v)), TrayItem::Separator];
    let mut urgent = false;
    if let Some(c) = &v.cant_think {
        items.push(TrayItem::Fix(format!("Fix: {}", c.short)));
        urgent = true;
    }
    if v.confirm.is_some() || v.settings_ask.is_some() {
        items.push(TrayItem::Answer);
        urgent = true;
    }
    if tray_can_stop(v) {
        items.push(TrayItem::Stop);
        urgent = true;
    }
    if urgent {
        items.push(TrayItem::Separator);
    }
    items.push(TrayItem::Open);
    items.push(TrayItem::Settings);
    if !v.recent.is_empty() {
        items.push(TrayItem::History);
    }
    if tray_update_visible(&v.update) {
        let (label, enabled) = tray_update_item(&v.update);
        items.push(TrayItem::Update { label, enabled });
    }
    items.push(TrayItem::Separator);
    items.push(TrayItem::Quit);
    items
}

/// The tray's updates item: its words and whether it can be clicked now.
pub(super) fn tray_update_item(u: &crate::contracts::UpdateView) -> (String, bool) {
    match u.phase.as_str() {
        "checking" | "verifying" => ("Checking for updates...".into(), false),
        "downloading" => match u.progress {
            Some(p) => (format!("Downloading Heffy {} ({:.0}%)", u.version, p * 100.0), false),
            None => (format!("Downloading Heffy {}", u.version), false),
        },
        "ready" => (format!("Restart to update to {}...", u.version), true),
        "installing" => ("Installing the update...".into(), false),
        /* 026-update-glow start */
        _ if update_glow(u).is_some() => (format!("Heffy {} is out...", u.available), true),
        /* 026-update-glow end */
        _ => ("Check for updates...".into(), true),
    }
}

#[cfg(test)]
mod tray_tests {
    use crate::contracts::{
        AppView, BrainState, BrainView, BuddyState, CantThink, ConfirmView, HistoryItem, SettingsAsk, TaskView,
        UpdateView,
    };
    use crate::ui::clicks::Button;

    use super::TrayItem;

    fn ready_view() -> AppView {
        AppView {
            brain: BrainView {
                state: BrainState::Ready,
                detail: None,
            },
            ..AppView::default()
        }
    }

    /// G2-1: no place for the item means no click counts (it fails closed);
    /// with one, a click of either button counts; a real Enter or Q counts on
    /// its own.
    #[test]
    fn a_tray_pick_needs_the_items_place_for_a_click_or_a_confirm_key() {
        let item = Some([100, 200, 300, 230]);
        let always = |_: Button, _: &[i32; 4]| true;
        let never = |_: Button, _: &[i32; 4]| false;
        assert!(
            !super::tray_pick_is_real(None, false, always),
            "a click with no place to check it against"
        );
        assert!(super::tray_pick_is_real(item, false, always));
        assert!(!super::tray_pick_is_real(item, false, never));
        assert!(super::tray_pick_is_real(None, true, never), "a real confirm key");
        let right_only = |b: Button, _: &[i32; 4]| b == Button::Right;
        assert!(super::tray_pick_is_real(item, false, right_only));
        // The click is asked about the item's own rectangle.
        let mut asked = Vec::new();
        super::tray_pick_is_real(item, false, |_, a| {
            asked.push(*a);
            false
        });
        assert_eq!(asked, vec![[100, 200, 300, 230]; 2]);
    }

    /* 026-update-glow start */
    #[test]
    fn the_tray_tooltip_and_item_say_a_new_version_is_available() {
        let glow = |phase: &str, version: &str, available: &str| UpdateView {
            phase: phase.into(),
            version: version.into(),
            available: available.into(),
            ..UpdateView::default()
        };
        assert_eq!(
            super::tray_update_tip(&glow("ready", "0.2.7", "")).as_deref(),
            Some("Heffy \u{2013} update 0.2.7 ready")
        );
        assert_eq!(
            super::tray_update_tip(&glow("downloading", "0.2.7", "")).as_deref(),
            Some("Heffy \u{2013} version 0.2.7 is out")
        );
        assert_eq!(
            super::tray_update_tip(&glow("idle", "", "0.2.7")).as_deref(),
            Some("Heffy \u{2013} version 0.2.7 is out")
        );
        assert_eq!(super::tray_update_tip(&glow("idle", "", "")), None);
        assert_eq!(super::tray_update_tip(&glow("checking", "", "")), None);
        let mut err = glow("idle", "", "");
        err.error = true;
        assert_eq!(super::tray_update_tip(&err), None, "an error alone does not light up");
        let mut admin = glow("ready", "0.2.7", "0.2.7");
        admin.admin = true;
        assert_eq!(
            super::tray_update_tip(&admin),
            None,
            "not while Heffy runs as administrator"
        );

        // The menu shows the item for an idle view with a newer version.
        assert!(super::tray_update_visible(&glow("idle", "", "0.2.7")));
        assert!(!super::tray_update_visible(&glow("idle", "", "")));
        assert_eq!(
            super::tray_update_item(&glow("idle", "", "0.2.7")),
            ("Heffy 0.2.7 is out...".into(), true)
        );
        let mut v = ready_view();
        v.update = glow("idle", "", "0.2.7");
        assert!(super::tray_items(&v).contains(&TrayItem::Update {
            label: "Heffy 0.2.7 is out...".into(),
            enabled: true,
        }));
    }
    /* 026-update-glow end */

    #[test]
    fn the_tray_item_follows_the_update() {
        let at = |phase: &str, progress: Option<f64>| {
            super::tray_update_item(&UpdateView {
                phase: phase.into(),
                version: "0.3.0".into(),
                progress,
                ..UpdateView::default()
            })
        };
        assert_eq!(at("idle", None), ("Check for updates...".into(), true));
        assert_eq!(at("checking", None), ("Checking for updates...".into(), false));
        assert_eq!(
            at("downloading", Some(0.42)),
            ("Downloading Heffy 0.3.0 (42%)".into(), false)
        );
        assert_eq!(at("ready", None), ("Restart to update to 0.3.0...".into(), true));
        assert_eq!(at("installing", None), ("Installing the update...".into(), false));
        assert_eq!(at("verifying", None), ("Checking for updates...".into(), false));
    }

    /// UX-7: the status line at the top is a dot and plain words about now.
    #[test]
    fn the_status_line_has_a_dot_and_plain_words() {
        let mut v = ready_view();
        assert_eq!(super::tray_status(&v), "\u{25cf} Ready");
        v.label = "Working".into();
        assert_eq!(super::tray_status(&v), "\u{25cf} Working");
        v.label.clear();
        v.listening = true;
        assert_eq!(super::tray_status(&v), "\u{25cf} Listening");
        v.listening = false;
        v.confirm = Some(ConfirmView::default());
        assert_eq!(super::tray_status(&v), "\u{25cf} Waiting for you");
        v.confirm = None;
        v.settings_ask = Some(SettingsAsk {
            reason: "unsafe".into(),
            ..SettingsAsk::default()
        });
        assert_eq!(super::tray_status(&v), "\u{25cf} Waiting for you");
        v.settings_ask = None;
        v.cant_think = Some(CantThink {
            short: "No brain connected".into(),
            fix: "connect".into(),
            ..CantThink::default()
        });
        assert_eq!(super::tray_status(&v), "\u{25cf} The brain isn't running");
        v.cant_think = None;
        v.brain.state = BrainState::Starting;
        assert_eq!(super::tray_status(&v), "\u{25cf} Starting the brain");
        v.brain.state = BrainState::Failed;
        assert_eq!(super::tray_status(&v), "\u{25cf} The brain isn't running");
    }

    /// UX-7: the fix comes first when Heffy cannot think, a waiting question
    /// comes first when it waits, and empty History or idle updates stay out.
    #[test]
    fn the_menu_puts_the_fix_or_question_first_and_hides_empty_items() {
        let mut v = ready_view();
        let items = super::tray_items(&v);
        assert_eq!(items[0], TrayItem::Status("\u{25cf} Ready".into()));
        assert_eq!(items[1], TrayItem::Separator);
        assert_eq!(items[2], TrayItem::Open);
        assert!(items.contains(&TrayItem::Settings));
        assert!(!items.contains(&TrayItem::History), "empty history is hidden");
        assert!(
            !items.iter().any(|i| matches!(i, TrayItem::Update { .. })),
            "idle updates are hidden"
        );
        assert_eq!(items.last(), Some(&TrayItem::Quit));

        v.cant_think = Some(CantThink {
            short: "Another program has my port".into(),
            fix: "brain".into(),
            ..CantThink::default()
        });
        let items = super::tray_items(&v);
        assert_eq!(
            items[2],
            TrayItem::Fix("Fix: Another program has my port".into()),
            "fix is first"
        );

        let mut v = ready_view();
        v.confirm = Some(ConfirmView::default());
        let items = super::tray_items(&v);
        assert_eq!(items[2], TrayItem::Answer, "a confirmation comes first");

        let mut v = ready_view();
        v.settings_ask = Some(SettingsAsk::default());
        let items = super::tray_items(&v);
        assert_eq!(items[2], TrayItem::Answer, "the settings question comes first too");
    }

    /// UX-7: Stop appears only while there is something to stop.
    #[test]
    fn stop_appears_only_when_heffy_is_busy_or_listening() {
        let mut v = ready_view();
        assert!(!super::tray_items(&v).contains(&TrayItem::Stop));
        v.listening = true;
        assert!(super::tray_items(&v).contains(&TrayItem::Stop));
        v.listening = false;
        v.task = Some(TaskView::default());
        assert!(super::tray_items(&v).contains(&TrayItem::Stop));
        v.task = None;
        v.live_on = true;
        assert!(super::tray_items(&v).contains(&TrayItem::Stop));
        v.live_on = false;
        v.label = "Working".into();
        assert!(super::tray_items(&v).contains(&TrayItem::Stop));
        v.label.clear();
        v.buddy = BuddyState::Thinking;
        assert!(super::tray_items(&v).contains(&TrayItem::Stop));
    }

    /// UX-7: History shows with history; updates show only while actual.
    #[test]
    fn history_and_updates_appear_only_when_current() {
        let mut v = ready_view();
        v.recent = vec![HistoryItem::default()];
        assert!(super::tray_items(&v).contains(&TrayItem::History));

        v.update = UpdateView {
            phase: "idle".into(),
            ..UpdateView::default()
        };
        assert!(
            !super::tray_items(&v)
                .iter()
                .any(|i| matches!(i, TrayItem::Update { .. }))
        );
        v.update = UpdateView {
            phase: "downloading".into(),
            version: "0.3.0".into(),
            progress: Some(0.42),
            ..UpdateView::default()
        };
        assert!(super::tray_items(&v).contains(&TrayItem::Update {
            label: "Downloading Heffy 0.3.0 (42%)".into(),
            enabled: false,
        }));
        v.update = UpdateView {
            phase: "ready".into(),
            version: "0.3.0".into(),
            ..UpdateView::default()
        };
        assert!(super::tray_items(&v).contains(&TrayItem::Update {
            label: "Restart to update to 0.3.0...".into(),
            enabled: true,
        }));
    }
}

#[cfg(test)]
mod panel_tests {
    use super::{Cell, RECT};
    use crate::contracts::{AppView, CantThink, ConfirmView};

    fn confirm(id: &str) -> ConfirmView {
        ConfirmView {
            id: id.into(),
            summary: "Send the email?".into(),
            seconds_left: 12.0,
            voice: false,
            detail: None,
        }
    }

    fn cant_think(short: &str) -> CantThink {
        CantThink {
            short: short.into(),
            line: format!("I can\u{2019}t think right now: {short}."),
            fix: "retry".into(),
            saved: false,
        }
    }

    /// UX-3a: only a new question id or a new brain error asks for the panel;
    /// the same question ticking down and the same error staying put do not.
    #[test]
    fn a_new_question_or_brain_error_needs_the_panel() {
        let old = AppView::default();
        let mut new = AppView::default();
        assert!(!super::needs_panel_for(&old, &new), "nothing new");

        new.confirm = Some(confirm("c1"));
        assert!(super::needs_panel_for(&old, &new), "a question appeared");
        let first = new.clone();
        let mut later = new.clone();
        later.confirm.as_mut().unwrap().seconds_left = 7.0;
        assert!(
            !super::needs_panel_for(&first, &later),
            "the same question ticking down"
        );
        let mut second = later.clone();
        second.confirm = Some(confirm("c2"));
        assert!(super::needs_panel_for(&later, &second), "a new question id");
        let mut gone = second.clone();
        gone.confirm = None;
        assert!(!super::needs_panel_for(&second, &gone), "a question ended");

        let old = AppView::default();
        let new = AppView {
            cant_think: Some(cant_think("No brain connected")),
            ..AppView::default()
        };
        assert!(super::needs_panel_for(&old, &new), "a brain error appeared");
        let first = new.clone();
        let mut same = new.clone();
        same.version = "0.2.4".into();
        assert!(!super::needs_panel_for(&first, &same), "the same error staying put");
        let mut changed = same.clone();
        changed.cant_think = Some(cant_think("Another program has my port"));
        assert!(super::needs_panel_for(&same, &changed), "a different brain error");
        let mut cleared = changed.clone();
        cleared.cant_think = None;
        assert!(!super::needs_panel_for(&changed, &cleared), "the error cleared");
    }

    /// The outcomes a fake WebView2 controller answers with on each refresh.
    /// Clones share the same flags, so a test can change what the next
    /// refresh does.
    #[derive(Clone)]
    struct FakeController {
        notify_ok: std::rc::Rc<Cell<bool>>,
        nudge_ok: std::rc::Rc<Cell<bool>>,
        restore_ok: std::rc::Rc<Cell<bool>>,
    }

    impl FakeController {
        fn new(ok: bool) -> Self {
            FakeController {
                notify_ok: std::rc::Rc::new(Cell::new(ok)),
                nudge_ok: std::rc::Rc::new(Cell::new(ok)),
                restore_ok: std::rc::Rc::new(Cell::new(ok)),
            }
        }

        fn set(&self, ok: bool) {
            self.notify_ok.set(ok);
            self.nudge_ok.set(ok);
            self.restore_ok.set(ok);
        }
    }

    /// A stand-in for one hosted window with a fake WebView2 behind the
    /// real [`super::PaintHost`] interface: the toggle and the refresh
    /// queue work on THIS host (not on copies of its fields), its refresh
    /// goes through the production refresh flow, and it records what was
    /// asked of it.
    struct FakeHost {
        hwnd: isize,
        live: bool,
        /// The page has a painted WebView; a failed refresh leaves it in
        /// the grey, unpainted state instead.
        painted: bool,
        refreshes: usize,
        rect: RECT,
        controller: FakeController,
        log: std::rc::Rc<std::cell::RefCell<Vec<Call>>>,
    }

    #[derive(Debug, PartialEq)]
    enum Call {
        /// One shield transaction with the affinity for every window.
        Affinity(bool, Vec<isize>),
        /// One WebView2 host refresh; the bool is the refresh result.
        Refresh(isize, bool),
    }

    impl super::PaintHost for FakeHost {
        fn hwnd(&self) -> isize {
            self.hwnd
        }

        fn live(&self) -> bool {
            self.live
        }

        fn refresh(&mut self) -> bool {
            self.refreshes += 1;
            let notify_ok = self.controller.notify_ok.clone();
            let nudge_ok = self.controller.nudge_ok.clone();
            let restore_ok = self.controller.restore_ok.clone();
            let ok = super::refresh_flow(|| notify_ok.get(), |_| nudge_ok.get(), |_| restore_ok.get(), self.rect);
            if !ok {
                self.painted = false;
            } else if self.live {
                self.painted = true;
            }
            self.log.borrow_mut().push(Call::Refresh(self.hwnd, ok));
            ok
        }
    }

    /// Owner bug 4: toggling "Let the model see Heffy" on, off and on again
    /// sets the affinity of every top-level window in one shield transaction
    /// BEFORE any WebView2 call (a capture that starts during the change
    /// cannot include a window under the old policy), refreshes each live
    /// WebView2 host so it keeps painting, reports the hosts whose refresh
    /// failed, and never resets the panel's painted state (no grey empty
    /// rectangle).
    #[test]
    fn toggling_see_heffy_keeps_the_panel_painted_and_refreshes_the_webview() {
        let mut toggle = super::SeeHeffy::new(false);
        let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Call>::new()));
        let controller = FakeController::new(true);
        let mut panel = fake(10, true, true, &log, &controller); // the panel
        let mut settings = fake(20, true, true, &log, &controller); // the Settings window
        let mut plain = fake(30, false, false, &log, &controller); // no controller yet
        let step = |toggle: &mut super::SeeHeffy,
                    on: bool,
                    panel: &mut FakeHost,
                    settings: &mut FakeHost,
                    plain: &mut FakeHost,
                    log: &std::rc::Rc<std::cell::RefCell<Vec<Call>>>|
         -> (bool, Vec<isize>) {
            let mut hosts: Vec<&mut dyn super::PaintHost> = vec![panel, settings, plain];
            let l = log.clone();
            let (changed, failed) = toggle.apply(on, &mut hosts, move |hwnds, on| {
                l.borrow_mut().push(Call::Affinity(on, hwnds.to_vec()));
            });
            (changed, failed)
        };

        // The first view already carries the value the shell started with.
        let (changed, failed) = step(&mut toggle, false, &mut panel, &mut settings, &mut plain, &log);
        assert!(!changed);
        assert!(failed.is_empty());
        assert!(log.borrow().is_empty(), "no change, no work");
        assert_eq!(panel.refreshes, 0);

        // Off -> on: ONE affinity transaction over every window comes before
        // any WebView2 refresh; only hosts with a WebView2 are refreshed,
        // and the painted pages stay painted.
        let (changed, failed) = step(&mut toggle, true, &mut panel, &mut settings, &mut plain, &log);
        assert!(changed && failed.is_empty());
        assert_eq!(
            *log.borrow(),
            vec![
                Call::Affinity(true, vec![10, 20, 30]),
                Call::Refresh(10, true),
                Call::Refresh(20, true),
            ],
            "every window protected in one transaction, then the WebViews"
        );
        assert_eq!(panel.refreshes, 1);
        assert!(panel.painted, "the panel stays painted");
        assert!(toggle.on());

        // On -> off: same phases, with false; the panel still stays painted.
        log.borrow_mut().clear();
        let (changed, failed) = step(&mut toggle, false, &mut panel, &mut settings, &mut plain, &log);
        assert!(changed && failed.is_empty());
        assert!(!toggle.on());
        assert_eq!(
            *log.borrow(),
            vec![
                Call::Affinity(false, vec![10, 20, 30]),
                Call::Refresh(10, true),
                Call::Refresh(20, true),
            ]
        );
        assert_eq!(panel.refreshes, 2);
        assert!(panel.painted, "the panel stays painted when the toggle is turned off");

        // Off -> on again: still painted, refreshed again.
        log.borrow_mut().clear();
        let (changed, failed) = step(&mut toggle, true, &mut panel, &mut settings, &mut plain, &log);
        assert!(changed && failed.is_empty());
        assert_eq!(log.borrow().len(), 3);
        assert_eq!(panel.refreshes, 3);
        assert!(panel.painted && settings.painted, "both painted pages stay painted");
        assert!(
            !plain.painted,
            "a host that had not painted is not marked painted by the toggle"
        );

        // Viewing the same value again does nothing.
        log.borrow_mut().clear();
        let (changed, failed) = step(&mut toggle, true, &mut panel, &mut settings, &mut plain, &log);
        assert!(!changed && failed.is_empty());
        assert!(log.borrow().is_empty());
        assert_eq!(panel.refreshes, 3);

        // A host whose refresh fails is reported for the retry queue, after
        // the affinity transaction has already protected every window. The
        // failed refresh leaves its live WebView in the grey, unpainted state.
        log.borrow_mut().clear();
        controller.set(false);
        let (changed, failed) = step(&mut toggle, false, &mut panel, &mut settings, &mut plain, &log);
        assert!(changed);
        assert_eq!(
            *log.borrow(),
            vec![
                Call::Affinity(false, vec![10, 20, 30]),
                Call::Refresh(10, false),
                Call::Refresh(20, false),
            ],
            "protection first, then the failed refreshes"
        );
        assert_eq!(failed, vec![10, 20], "both live hosts failed and are retried later");
        assert!(
            !panel.painted && !settings.painted,
            "a failed refresh leaves a painted WebView grey and unpainted"
        );
        assert!(!plain.painted, "a host without a WebView is not painted");

        // The failed hosts are queued and the next tick retries them; once
        // the controller accepts the refresh they are painted again.
        let mut queue = super::RefreshQueue::new(0);
        queue.hold(&failed);
        controller.set(true);
        log.borrow_mut().clear();
        let mut hosts: Vec<&mut dyn super::PaintHost> = vec![&mut panel, &mut settings, &mut plain];
        assert!(queue.tick(0, &mut hosts), "the queued hosts are retried");
        assert_eq!(
            *log.borrow(),
            vec![Call::Refresh(10, true), Call::Refresh(20, true)],
            "only the failed live hosts are retried"
        );
        assert!(
            panel.painted && settings.painted,
            "a successful retry paints the WebViews again"
        );
        assert!(!plain.painted, "the host without a WebView stays unpainted");
    }

    /// Owner bug 4, review: a WebView2 refresh that fails (a refused nudge
    /// or bounds restore) is retried on the next UI ticks until it
    /// succeeds, so a host cannot sit undersized until the next change. A
    /// new affinity epoch queues every live host again.
    #[test]
    fn a_failed_webview_refresh_is_retried_on_the_next_ticks_until_it_succeeds() {
        let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Call>::new()));
        let ten_controller = FakeController::new(true);
        ten_controller.restore_ok.set(false);
        let controller = FakeController::new(true);
        let mut ten = fake(10, true, true, &log, &ten_controller);
        let mut twenty = fake(20, true, true, &log, &controller);
        let mut plain = fake(30, false, false, &log, &controller);
        let step = |queue: &mut super::RefreshQueue,
                    epoch: u64,
                    ten: &mut FakeHost,
                    twenty: &mut FakeHost,
                    plain: &mut FakeHost|
         -> bool {
            let mut hosts: Vec<&mut dyn super::PaintHost> = vec![ten, twenty, plain];
            queue.tick(epoch, &mut hosts)
        };
        let mut queue = super::RefreshQueue::new(0);
        // New epoch: every live host is queued and tried once; the failed
        // one stays queued and its WebView turns grey and unpainted.
        assert!(
            step(&mut queue, 1, &mut ten, &mut twenty, &mut plain),
            "refreshes were asked"
        );
        assert_eq!(
            *log.borrow(),
            vec![Call::Refresh(10, false), Call::Refresh(20, true)],
            "only live hosts are tried"
        );
        assert!(!ten.painted, "a failed refresh leaves ten unpainted");
        assert!(twenty.painted, "a successful refresh keeps twenty painted");
        assert!(!plain.painted, "a host without a WebView never becomes painted");
        // Same epoch, one tick later: only the failed host is retried, and
        // it succeeds now, painting its WebView again.
        ten_controller.restore_ok.set(true);
        log.borrow_mut().clear();
        assert!(step(&mut queue, 1, &mut ten, &mut twenty, &mut plain));
        assert_eq!(
            *log.borrow(),
            vec![Call::Refresh(10, true)],
            "only the failed host is retried"
        );
        assert!(ten.painted, "the successful retry paints ten again");
        // Nothing is owed any more: a tick on the same epoch asks nothing.
        log.borrow_mut().clear();
        assert!(!step(&mut queue, 1, &mut ten, &mut twenty, &mut plain));
        assert!(log.borrow().is_empty(), "nothing is owed any more");
        // A later epoch queues every live host again.
        assert!(step(&mut queue, 2, &mut ten, &mut twenty, &mut plain));
        assert_eq!(
            *log.borrow(),
            vec![Call::Refresh(10, true), Call::Refresh(20, true)],
            "a new affinity epoch refreshes every live host"
        );
        // Hosts the toggle's own immediate refresh failed for join the
        // queue and are retried without waiting for a new epoch. A handle
        // that no longer belongs to a hosted window is not tried (a window
        // that was closed needs no refresh).
        log.borrow_mut().clear();
        queue.hold(&[15, 10]);
        assert!(step(&mut queue, 2, &mut ten, &mut twenty, &mut plain));
        assert_eq!(*log.borrow(), vec![Call::Refresh(10, true)]);
        assert!(ten.painted && twenty.painted && !plain.painted);
    }

    fn normal_rect() -> RECT {
        RECT {
            left: 0,
            top: 0,
            right: 400,
            bottom: 300,
        }
    }

    /// Review round 2, finding 3: a refused position notify must not stop
    /// the bounds restoration, so a host left undersized by an earlier
    /// failed refresh is still given its real rect; the refresh only counts
    /// as done when the notify, the nudge and the real bounds went through.
    #[test]
    fn a_refused_notify_still_restores_the_bounds() {
        let rect = normal_rect();
        let bounds = std::rc::Rc::new(std::cell::RefCell::new(Vec::<RECT>::new()));
        // Notify refused: the nudge and the real bounds are still set, but
        // the refresh is not done and will be retried.
        let pushed = bounds.clone();
        let mut nudge = move |n: RECT| {
            pushed.borrow_mut().push(n);
            true
        };
        let pushed = bounds.clone();
        let mut restore = move |b: RECT| {
            pushed.borrow_mut().push(b);
            true
        };
        let mut notify = || false;
        assert!(!super::refresh_flow(&mut notify, &mut nudge, &mut restore, rect));
        assert_eq!(bounds.borrow().len(), 2, "nudge and restore were attempted");
        assert_eq!(bounds.borrow()[1], rect, "the real rect was restored");
    }

    /// Review round 2, finding 2: a refused bounds nudge is not a successful
    /// refresh, so the queue retries the host, but the real bounds are still
    /// restored.
    #[test]
    fn a_refused_nudge_is_not_done_and_still_restores_the_bounds() {
        let rect = normal_rect();
        let bounds = std::rc::Rc::new(std::cell::RefCell::new(Vec::<RECT>::new()));
        let pushed = bounds.clone();
        let mut nudge = move |n: RECT| {
            pushed.borrow_mut().push(n);
            false
        };
        let pushed = bounds.clone();
        let mut restore = move |b: RECT| {
            pushed.borrow_mut().push(b);
            true
        };
        let mut notify = || true;
        assert!(!super::refresh_flow(&mut notify, &mut nudge, &mut restore, rect));
        assert_eq!(bounds.borrow().len(), 2, "nudge and restore were attempted");
        assert_eq!(bounds.borrow()[1], rect, "the real rect was restored");
    }

    #[test]
    fn a_successful_nudge_and_restore_counts_as_done() {
        let rect = normal_rect();
        let bounds = std::rc::Rc::new(std::cell::RefCell::new(Vec::<RECT>::new()));
        let pushed = bounds.clone();
        let mut nudge = move |n: RECT| {
            pushed.borrow_mut().push(n);
            true
        };
        let pushed = bounds.clone();
        let mut restore = move |b: RECT| {
            pushed.borrow_mut().push(b);
            true
        };
        let mut notify = || true;
        assert!(super::refresh_flow(&mut notify, &mut nudge, &mut restore, rect));
        assert_eq!(bounds.borrow().len(), 2, "nudge and restore were attempted");
        assert_eq!(
            bounds.borrow()[0],
            RECT {
                left: rect.left,
                top: rect.top,
                right: rect.right - 1,
                bottom: rect.bottom - 1,
            },
            "the nudge shifted the rect by one pixel"
        );
        assert_eq!(bounds.borrow()[1], rect, "the real rect was restored");
    }

    #[test]
    fn a_tiny_rect_is_restored_without_a_nudge() {
        let tiny = RECT {
            left: 0,
            top: 0,
            right: 2,
            bottom: 2,
        };
        let mut nudged = 0;
        let mut restored = Vec::<RECT>::new();
        assert!(super::refresh_flow(
            || true,
            |_| {
                nudged += 1;
                true
            },
            |b| {
                restored.push(b);
                true
            },
            tiny
        ));
        assert_eq!(nudged, 0);
        assert_eq!(restored, vec![tiny]);
    }

    #[test]
    fn a_refused_restore_is_not_done() {
        assert!(!super::refresh_flow(|| true, |_| true, |_| false, normal_rect()));
    }

    fn fake(
        hwnd: isize,
        live: bool,
        painted: bool,
        log: &std::rc::Rc<std::cell::RefCell<Vec<Call>>>,
        controller: &FakeController,
    ) -> FakeHost {
        FakeHost {
            hwnd,
            live,
            painted,
            refreshes: 0,
            rect: RECT {
                left: 0,
                top: 0,
                right: 400,
                bottom: 300,
            },
            controller: controller.clone(),
            log: log.clone(),
        }
    }
}
