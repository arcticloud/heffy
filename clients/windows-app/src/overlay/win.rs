//! The overlay thread: one click-through, top-most, capture-excluded window
//! per monitor (class `HeffyOverlay`), DirectComposition content, its own
//! message loop. Frames run at the compositor's clock while something moves
//! and stop when nothing does: an idle companion costs ~0 % CPU.

use super::anim::{Rect, Vec2};
use super::model::{ConfirmButton, Model, TopButton, foreground_tip, home_tip};
use super::render::{Gfx, Target, build_scene};
use super::theme::Palette;
use super::{Msg, Options, WM_OVERLAY_WAKE};
use crate::contracts::UiAction;
use std::cell::{Cell, RefCell};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError};
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmFlush, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::{
    GetCurrentInputMessageSource, IMDT_MOUSE, IMO_HARDWARE, INPUT_MESSAGE_ORIGIN_ID, INPUT_MESSAGE_SOURCE,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

/// The window class other packages skip in hit and z-order checks.
pub const CLASS: PCWSTR = w!("HeffyOverlay");

#[derive(Clone, Copy, Debug)]
enum Event {
    Down { injected: bool },
    Up { injected: bool },
    Move,
    Displays,
    Settings,
}

thread_local! {
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static HAND: Cell<bool> = const { Cell::new(false) };
}

fn push(e: Event) {
    EVENTS.with(|v| v.borrow_mut().push(e));
}

/// Whether the mouse message being handled did not come from the mouse.
/// Require a hardware mouse for both edges. `SendInput` gives
/// `IMO_INJECTED`, and a message another process posted (`PostMessage`
/// of WM_LBUTTONDOWN/UP after `SetCursorPos`) gives `IMO_UNAVAILABLE`.
fn injected_now() -> bool {
    let mut src = INPUT_MESSAGE_SOURCE::default();
    let ok = unsafe { GetCurrentInputMessageSource(&mut src).is_ok() };
    !ok || src.deviceType != IMDT_MOUSE || !origin_is_person(src.originId)
}

pub(crate) fn origin_is_person(origin: INPUT_MESSAGE_ORIGIN_ID) -> bool {
    origin == IMO_HARDWARE
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_NCHITTEST => LRESULT(HTCLIENT as isize),
            WM_SETCURSOR => {
                let id = if HAND.with(Cell::get) { IDC_HAND } else { IDC_ARROW };
                if let Ok(c) = LoadCursorW(None, id) {
                    SetCursor(Some(c));
                }
                LRESULT(1)
            }
            WM_LBUTTONDOWN => {
                push(Event::Down {
                    injected: injected_now(),
                });
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                push(Event::Up {
                    injected: injected_now(),
                });
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                push(Event::Move);
                LRESULT(0)
            }
            WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_LBUTTONDBLCLK => LRESULT(0),
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                push(Event::Displays);
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                push(Event::Settings);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                LRESULT(0)
            }
            // Never closed by the user (Alt+F4 cannot reach it anyway).
            WM_CLOSE => LRESULT(0),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// One monitor: its window and swap chain.
struct Surface {
    hwnd: HWND,
    rect: Rect,
    scale: f64,
    target: Target,
    clickable: bool,
    blank: bool,
}

pub struct Monitor {
    pub rect: Rect,
    pub work: Rect,
    pub primary: bool,
    pub scale: f64,
}

fn rect_px(r: RECT) -> Rect {
    Rect::new(
        r.left.into(),
        r.top.into(),
        (r.right - r.left).into(),
        (r.bottom - r.top).into(),
    )
}

fn monitor_info(h: HMONITOR) -> Option<MONITORINFO> {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetMonitorInfoW(h, &mut mi).as_bool() }.then_some(mi)
}

fn foreground_bounds() -> Option<(HWND, Rect)> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid()
            || hwnd == GetDesktopWindow()
            || hwnd == GetShellWindow()
            || IsIconic(hwnd).as_bool()
            || !IsWindowVisible(hwnd).as_bool()
        {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let mut class = [0u16; 256];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        if heffy_windows::winlist::is_shell_window(&String::from_utf16_lossy(&class[..n])) {
            return None;
        }
        let mut bounds = RECT::default();
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut bounds as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .ok()?;
        let bounds = rect_px(bounds);
        (bounds.w > 0.0 && bounds.h > 0.0).then_some((hwnd, bounds))
    }
}

/// Monitors in virtual-screen physical pixels (the calling thread must be
/// per-monitor DPI aware v2).
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        unsafe {
            let out = &mut *(lp.0 as *mut Vec<Monitor>);
            if let Some(mi) = monitor_info(h) {
                let (mut dx, mut dy) = (96u32, 96u32);
                let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
                out.push(Monitor {
                    rect: rect_px(mi.rcMonitor),
                    work: rect_px(mi.rcWork),
                    primary: mi.dwFlags & MONITORINFOF_PRIMARY != 0,
                    scale: dx.max(96) as f64 / 96.0,
                });
            }
            TRUE
        }
    }
    let mut out: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

pub fn cursor() -> Vec2 {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    Vec2::new(p.x as f64, p.y as f64)
}

/// Windows "apps use light theme" (0 = dark). Dark when unknown.
fn system_dark() -> bool {
    let mut v: u32 = 0;
    let mut n = 4u32;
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

type WaitClock = unsafe extern "system" fn(u32, *const HANDLE, u32) -> u32;

/// `DCompositionWaitForCompositorClock` (Windows 11), looked up at run time
/// so the app still starts where it is missing.
fn compositor_clock() -> Option<WaitClock> {
    unsafe {
        let m = GetModuleHandleW(w!("dcomp.dll"))
            .or_else(|_| LoadLibraryExW(w!("dcomp.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32))
            .ok()?;
        let f = GetProcAddress(m, windows::core::s!("DCompositionWaitForCompositorClock"))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, WaitClock>(
            f,
        ))
    }
}

struct Overlay {
    gfx: Gfx,
    surfaces: Vec<Surface>,
    model: Model,
    pal: Palette,
    actions: Sender<UiAction>,
    opts: Options,
    t0: Instant,
    capture_visible: bool,
    shown: bool,
    press: Option<(ConfirmButton, bool, f64)>,
    top_press: Option<(TopButton, bool, f64)>,
    hover: Option<ConfirmButton>,
    top_hover: Option<TopButton>,
    /// Global px rects of the pill and its buttons, from the last frame.
    pill_px: Option<(Rect, Option<Rect>, Rect)>,
    /// Global px rects of the compact top status pill and its Stop button.
    top_px: Option<(Rect, Rect)>,
    /// The summary fits the pill: its third button is Yes, not "Open panel".
    pill_fits: bool,
    /// Submitted a full-opacity frame for this question on its monitor.
    pill_drawn: bool,
    pill_logged: bool,
    clock: Option<WaitClock>,
    dirty: bool,
    last_pointer: Vec2,
    primary_work: Rect,
    primary_scale: f64,
    home_check: f64,
    act_window: Option<HWND>,
    frames: u64,
    /// The click witness's count of moves programs made, at the last look.
    moves_seen: u64,
}

impl Overlay {
    fn now(&self) -> f64 {
        self.t0.elapsed().as_secs_f64() + 1.0
    }

    fn log(&self, s: &str) {
        if self.opts.log {
            println!("overlay: {s}");
        }
    }

    fn scale_at(&self, p: Vec2) -> f64 {
        self.surfaces
            .iter()
            .find(|s| s.rect.contains(p))
            .map_or_else(|| self.surfaces.first().map_or(1.0, |s| s.scale), |s| s.scale)
    }

    fn set_home(&mut self) {
        let scale = self.primary_scale;
        let tip = home_tip(self.primary_work, self.model.tip_extent(scale), scale);
        if tip != self.model.home {
            self.dirty = true;
        }
        self.model.set_home(tip, scale);
    }

    fn check_home(&mut self, now: f64) {
        if now < self.home_check {
            return;
        }
        self.home_check = now + 1.0;
        // The primary monitor contains the virtual desktop's origin.
        let h = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
        if let Some(mi) = monitor_info(h) {
            self.primary_work = rect_px(mi.rcWork);
            self.set_home();
        }
    }

    fn create_surface(&self, m: &Monitor) -> Result<Surface, String> {
        unsafe {
            let ex = WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_NOREDIRECTIONBITMAP;
            let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let r = m.rect;
            let hwnd = CreateWindowExW(
                ex,
                CLASS,
                w!("Heffy overlay"),
                WS_POPUP,
                r.x as i32,
                r.y as i32,
                r.w as i32,
                r.h as i32,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .map_err(|e| format!("CreateWindowExW: {e}"))?;
            // Layered + transparent: hit tests pass through. Full alpha: the
            // DirectComposition content carries its own per-pixel alpha.
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            // A refusal holds frames while the window shows (S11c).
            if let Err(e) = crate::ui::shield::set_affinity(hwnd, self.capture_visible) {
                self.log(&e);
            }
            let target = match self.gfx.target(hwnd, r.w as u32, r.h as u32) {
                Ok(t) => t,
                Err(e) => {
                    let was_visible = IsWindowVisible(hwnd).as_bool();
                    let _ = DestroyWindow(hwnd);
                    if was_visible {
                        crate::ui::shield::note_changed();
                    }
                    crate::ui::shield::forget(hwnd.0 as isize);
                    return Err(format!("swap chain: {e}"));
                }
            };
            if self.shown {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                crate::ui::shield::note_changed();
            }
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            Ok(Surface {
                hwnd,
                rect: r,
                scale: m.scale,
                target,
                clickable: false,
                blank: true,
            })
        }
    }

    fn rebuild(&mut self) {
        self.pill_drawn = false;
        self.press = None;
        self.top_press = None;
        for s in self.surfaces.drain(..) {
            let was_visible = unsafe { IsWindowVisible(s.hwnd).as_bool() };
            unsafe {
                let _ = DestroyWindow(s.hwnd);
            }
            if was_visible {
                crate::ui::shield::note_changed();
            }
            crate::ui::shield::forget(s.hwnd.0 as isize);
        }
        let monitors = monitors();
        if let Some(m) = monitors.iter().find(|m| m.primary).or(monitors.first()) {
            self.primary_work = m.work;
            self.primary_scale = m.scale;
            self.set_home();
        }
        for m in monitors {
            match self.create_surface(&m) {
                Ok(s) => self.surfaces.push(s),
                Err(e) => self.log(&format!("monitor {:?}: {e}", m.rect)),
            }
        }
        self.log(&format!(
            "{} monitor(s): {}",
            self.surfaces.len(),
            self.surfaces
                .iter()
                .map(|s| format!("{}x{}@{},{} x{:.2}", s.rect.w, s.rect.h, s.rect.x, s.rect.y, s.scale))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        self.dirty = true;
    }

    fn set_capture_visible(&mut self, on: bool) {
        self.capture_visible = on;
        for s in &self.surfaces {
            if let Err(e) = crate::ui::shield::set_affinity(s.hwnd, on) {
                self.log(&e);
            }
        }
    }

    fn apply(&mut self, cmd: crate::contracts::OverlayCmd) {
        use crate::contracts::OverlayCmd as C;
        match &cmd {
            C::VisibleToCapture { visible } => self.set_capture_visible(*visible),
            // U3-8: "Show companion" off hides the companion in the model
            // only; the surfaces stay up (blank), so a confirmation and the
            // drawings still show.
            C::Show { .. } => {}
            C::Confirm { .. } => {
                self.pill_drawn = false;
                self.press = None;
                self.top_press = None;
                self.pill_px = None;
                self.top_px = None;
                // Keep the pill above windows that went top-most since.
                for s in &self.surfaces {
                    unsafe {
                        let _ = SetWindowPos(
                            s.hwnd,
                            Some(HWND_TOPMOST),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
            }
            _ => {}
        }
        let now = self.now();
        let p = cursor();
        self.model.set_pointer_scale(self.scale_at(p));
        let s = self.scale_at(self.model.tip);
        self.check_home(now);
        self.set_home();
        match cmd {
            C::Act { ripple } => {
                let foreground = foreground_bounds();
                let hwnd = foreground.map_or(HWND::default(), |(hwnd, _)| hwnd);
                let point = foreground_tip(foreground.map(|(_, r)| r), self.primary_work);
                self.model.act(point, now, p, s, ripple, Some(hwnd) == self.act_window);
                if self.model.confirm.is_none() {
                    self.act_window = Some(hwnd);
                }
            }
            cmd => {
                if matches!(cmd, C::Point { .. } | C::Ink { .. } | C::Draw { .. }) {
                    self.act_window = None;
                }
                self.model.apply(cmd, now, p, s);
            }
        }
        self.dirty = true;
    }

    /// The hook timestamps the press before this thread processes it.
    /// A slow frame must never make an early press count as armed.
    fn witnessed_yes(&self) -> bool {
        let Some((_, _, r)) = self.pill_px else { return false };
        let Some(entered) = self.model.confirm.as_ref().and_then(|c| c.yes_entered) else {
            return false;
        };
        let area = [
            r.x.floor() as i32,
            r.y.floor() as i32,
            r.right().ceil() as i32,
            r.bottom().ceil() as i32,
        ];
        self.pill_drawn && crate::ui::clicks::take_pill_click(area, self.now() - entered - super::model::DWELL)
    }

    /// Which confirmation button is under `p`.
    fn button_at(&self, p: Vec2) -> Option<ConfirmButton> {
        let (_, no, yes) = self.pill_px?;
        if no.is_some_and(|no| no.inset(-2.0, -2.0).contains(p)) {
            Some(ConfirmButton::No)
        } else if yes.inset(-2.0, -2.0).contains(p) {
            Some(if self.pill_fits {
                ConfirmButton::Yes
            } else {
                ConfirmButton::Panel
            })
        } else {
            None
        }
    }

    /// Which part of the compact top status pill is under `p`.
    fn top_button_at(&self, p: Vec2) -> Option<TopButton> {
        let (body, stop) = self.top_px?;
        if stop.inset(-2.0, -2.0).contains(p) {
            Some(TopButton::Stop)
        } else if body.inset(-2.0, -2.0).contains(p) {
            Some(TopButton::Body)
        } else {
            None
        }
    }

    /// Clicks pass through everywhere except over the confirmation pill or
    /// the compact status pill: only the window under the pointer, only
    /// while the pointer is on it.
    fn update_click(&mut self, p: Vec2) {
        let now = self.now();
        let over_confirm =
            self.model.confirm.is_some() && self.pill_px.is_some_and(|(r, _, _)| r.inset(-2.0, -2.0).contains(p));
        let over_top = self.model.confirm.is_none()
            && self.model.top_visible(now)
            && self.top_px.is_some_and(|(r, _)| r.inset(-2.0, -2.0).contains(p));
        let over = over_confirm || over_top;
        // U3-4: only the mouse arms Yes. `real`: the hook saw the mouse
        // itself end its last move here (SetCursorPos and SendInput do
        // not count); `tainted`: a program moved the pointer since the last
        // look, which disarms Yes until the pointer goes away again.
        let real = crate::ui::clicks::real_point_at((p.x.round() as i32, p.y.round() as i32), 3);
        let moves = crate::ui::clicks::injected_moves();
        let tainted = moves != self.moves_seen;
        self.moves_seen = moves;
        let away = super::model::AWAY_PT * self.scale_at(p);
        let far = self.pill_px.is_some_and(|(r, _, _)| !r.inset(-away, -away).contains(p));
        // Hovering pauses the countdown only for the mouse.
        self.model.hover_confirm(over_confirm && real, now);
        let hover = if over_confirm { self.button_at(p) } else { None };
        self.model.pointer(hover, far, real && self.pill_drawn, tainted, now);
        if hover != self.hover {
            self.hover = hover;
            self.dirty = true;
        }
        let top_hover = if over_top { self.top_button_at(p) } else { None };
        if top_hover != self.top_hover {
            self.top_hover = top_hover;
            self.dirty = true;
        }
        HAND.with(|h| h.set(hover.is_some() || top_hover.is_some()));
        for s in &mut self.surfaces {
            let want = over && s.rect.contains(p);
            if want != s.clickable {
                s.clickable = want;
                unsafe {
                    let ex = GetWindowLongPtrW(s.hwnd, GWL_EXSTYLE);
                    let t = WS_EX_TRANSPARENT.0 as isize;
                    SetWindowLongPtrW(s.hwnd, GWL_EXSTYLE, if want { ex & !t } else { ex | t });
                }
            }
        }
    }

    fn events(&mut self) {
        let evs: Vec<Event> = EVENTS.with(|v| std::mem::take(&mut *v.borrow_mut()));
        for e in evs {
            let p = cursor();
            match e {
                Event::Move => self.update_click(p),
                Event::Down { injected } => {
                    let at = self.now();
                    let top = if self.model.confirm.is_none() {
                        self.top_button_at(p)
                    } else {
                        None
                    };
                    if let Some(b) = top {
                        self.top_press = Some((b, injected, at));
                        self.press = None;
                    } else {
                        self.top_press = None;
                        self.press = self.button_at(p).map(|b| (b, injected, at));
                        if self.press.is_none() {
                            // A press off the pills: give the clicks back at once.
                            self.pill_px = None;
                            self.update_click(p);
                        }
                    }
                }
                Event::Up { injected } => {
                    if let Some((b, _inj, at)) = self.top_press.take() {
                        if self.top_button_at(p) == Some(b) {
                            if let Some(a) = self.model.click_top(b, at) {
                                self.log(&format!("top pill click: {a:?}"));
                                let _ = self.actions.send(a);
                            }
                            self.dirty = true;
                            self.update_click(p);
                        }
                    } else if let Some((b, inj, at)) = self.press.take() {
                        if self.button_at(p) == Some(b) {
                            // The model restarts the settle on an unarmed
                            // press. Every armed Yes also needs both edges.
                            let armed =
                                b == ConfirmButton::Yes && self.model.confirm.as_ref().is_some_and(|c| c.yes_armed(at));
                            let unverified = inj || injected || (armed && !self.witnessed_yes());
                            if let Some(a) = self.model.click_confirm(b, unverified, at) {
                                self.log(&format!("confirm click: {a:?}"));
                                let _ = self.actions.send(a);
                            }
                            self.dirty = true;
                            self.update_click(p);
                        }
                    }
                }
                Event::Displays => self.rebuild(),
                Event::Settings => {
                    let pal = Palette::new(self.opts.dark.unwrap_or_else(system_dark));
                    if pal != self.pal {
                        self.pal = pal;
                        self.dirty = true;
                    }
                }
            }
        }
        for l in self.model.log.drain(..) {
            if self.opts.log {
                println!("overlay: {l}");
            }
        }
    }

    /// Advance and draw one frame on every monitor that shows something.
    fn frame(&mut self) {
        let now = self.now();
        let p = cursor();
        self.model.set_pointer_scale(self.scale_at(p));
        let s = self.scale_at(self.model.tip);
        self.set_home();
        self.model.advance(p, s, now);
        for a in self.model.outbox.drain(..) {
            if self.opts.log {
                println!("overlay: countdown ended: {a:?}");
            }
            let _ = self.actions.send(a);
        }
        let mons: Vec<(Rect, f64)> = self.surfaces.iter().map(|s| (s.rect, s.scale)).collect();
        let pal = self.pal;
        let mut scene = build_scene(&self.model, &self.gfx.text, pal, mons, p, self.hover);
        scene.top_hover = self.top_hover;
        self.pill_px = scene.confirm_px();
        self.top_px = scene.top_px();
        // U3-4: the engine keeps the pointer this far from a waiting pill.
        heffy_windows::pillguard::set(self.pill_px.map(|(r, _, _)| {
            let m = super::model::PILL_GUARD_PT * self.scale_at(Vec2::new(r.x, r.y));
            [r.x - m, r.y - m, r.x + r.w + m, r.y + r.h + m]
        }));
        self.pill_fits = scene.confirm.as_ref().is_some_and(|c| c.fits);
        if self.opts.log && self.pill_px.is_some() != self.pill_logged {
            self.pill_logged = self.pill_px.is_some();
            if let Some((r, no, yes)) = self.pill_px {
                let c = |r: Rect| format!("{:.0},{:.0},{:.0},{:.0}", r.x, r.y, r.w, r.h);
                let no = no.map_or_else(|| "none".to_string(), c);
                println!("overlay: confirm pill at {} no {} yes {}", c(r), no, c(yes));
            }
        }
        let mut failed = None;
        let mut presented = false;
        if self.shown {
            for surf in &mut self.surfaces {
                let r = surf.rect;
                if super::render::surface_draws(&scene, r) {
                    if let Err(e) = self.gfx.frame(&surf.target, r, Some(&scene)) {
                        failed = Some(e);
                    } else if self.pill_px.is_some_and(|(pill, _, _)| r.contains(pill.center())) {
                        presented = true;
                    }
                    surf.blank = false;
                } else if !surf.blank {
                    if let Err(e) = self.gfx.frame(&surf.target, r, None) {
                        failed = Some(e);
                    }
                    surf.blank = true;
                }
            }
        }
        drop(scene);
        if failed.is_some() || !presented {
            self.pill_drawn = false;
            self.press = None;
        } else if !self.pill_drawn {
            let submitted = self.now();
            if let Some(c) = self.model.confirm.as_mut().filter(|c| now >= c.shown_at()) {
                c.settle_from = submitted;
                c.away = false;
                c.yes_entered = None;
                self.pill_drawn = true;
            }
        }
        self.frames += 1;
        self.dirty = false;
        self.last_pointer = p;
        self.update_click(p);
        if let Some(e) = failed {
            self.log(&format!("frame failed ({e}); recreating the device"));
            match Gfx::new() {
                Ok(g) => {
                    self.gfx = g;
                    self.rebuild();
                }
                Err(e) => self.log(&format!("device: {e}")),
            }
        }
    }

    /// Sleep until the next compositor frame (vsync-aligned), or ~16 ms.
    fn wait_frame(&self) {
        unsafe {
            if let Some(f) = self.clock {
                let r = f(0, std::ptr::null(), 32);
                if r != WAIT_FAILED.0 {
                    return;
                }
            }
            if DwmFlush().is_err() {
                let _ = MsgWaitForMultipleObjectsEx(None, 16, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
        }
    }
}

pub(super) fn run(rx: Receiver<Msg>, actions: Sender<UiAction>, opts: Options, ready: SyncSender<Result<u32, String>>) {
    unsafe {
        // Physical pixels everywhere, whatever the process default is.
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let hinst = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(e) => {
                let _ = ready.send(Err(e.to_string()));
                return;
            }
        };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            let _ = ready.send(Err(format!("RegisterClassExW: {:?}", GetLastError())));
            return;
        }
        let gfx = match Gfx::new() {
            Ok(g) => g,
            Err(e) => {
                let _ = ready.send(Err(format!("Direct2D/DirectComposition: {e}")));
                return;
            }
        };
        let mut ov = Overlay {
            gfx,
            surfaces: Vec::new(),
            model: Model::new(),
            pal: Palette::new(opts.dark.unwrap_or_else(system_dark)),
            actions,
            capture_visible: opts.visible_to_capture,
            opts,
            t0: Instant::now(),
            shown: true,
            press: None,
            top_press: None,
            hover: None,
            top_hover: None,
            pill_px: None,
            top_px: None,
            pill_fits: false,
            pill_drawn: false,
            pill_logged: false,
            clock: compositor_clock(),
            dirty: true,
            last_pointer: cursor(),
            primary_work: Rect::default(),
            primary_scale: 1.0,
            home_check: 0.0,
            act_window: None,
            moves_seen: crate::ui::clicks::injected_moves(),
            frames: 0,
        };
        ov.rebuild();
        if ov.surfaces.is_empty() {
            let _ = ready.send(Err("no monitor could get an overlay window".into()));
            return;
        }
        let _ = ready.send(Ok(GetCurrentThreadId()));
        let started = Instant::now();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    ov.finish(started);
                    return;
                }
                if msg.hwnd.is_invalid() && msg.message == WM_OVERLAY_WAKE {
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            loop {
                match rx.try_recv() {
                    Ok(Msg::Cmd(c)) => ov.apply(c),
                    Ok(Msg::Quit) | Err(TryRecvError::Disconnected) => {
                        ov.finish(started);
                        return;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            ov.events();
            let now = ov.now();
            ov.check_home(now);
            let p = cursor();
            ov.model.set_pointer_scale(ov.scale_at(p));
            let s = ov.scale_at(ov.model.tip);
            let moving = ov.model.animating(p, s, now);
            if moving || ov.dirty || ov.model.next_event().is_some_and(|t| t <= now) {
                ov.frame();
            }
            let now = ov.now();
            if ov.model.animating(p, s, now) {
                ov.wait_frame();
                continue;
            }
            // Idle: wake for messages, a scheduled change, or a work-area check.
            let mut timeout = 1000;
            if let Some(t) = ov.model.next_event() {
                timeout = timeout.min((((t - now) * 1000.0).ceil().max(1.0)) as u32);
            }
            if ((ov.model.follow && ov.model.visible) || ov.model.top_visible(now)) && ov.shown {
                timeout = timeout.min(50);
            }
            let _ = MsgWaitForMultipleObjectsEx(None, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            // A pointer move while idle: a frame only if the companion must
            // follow or the top status pill can be clicked.
            let np = cursor();
            let nnow = ov.now();
            if np != ov.last_pointer && ov.model.top_visible(nnow) {
                ov.dirty = true;
            }
        }
    }
}

impl Overlay {
    fn finish(&mut self, started: Instant) {
        heffy_windows::pillguard::set(None);
        let secs = started.elapsed().as_secs_f64();
        self.log(&format!("{} frames in {:.1} s", self.frames, secs));
        for s in self.surfaces.drain(..) {
            let was_visible = unsafe { IsWindowVisible(s.hwnd).as_bool() };
            unsafe {
                let _ = DestroyWindow(s.hwnd);
            }
            if was_visible {
                crate::ui::shield::note_changed();
            }
            crate::ui::shield::forget(s.hwnd.0 as isize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::{IMO_INJECTED, IMO_SYSTEM, IMO_UNAVAILABLE};

    /// S11f: the class the overlay registers is the one the window checks
    /// look for (and they also want this process's id).
    #[test]
    fn the_overlay_class_is_the_one_the_checks_know() {
        assert_eq!(unsafe { CLASS.to_string() }.unwrap(), heffy_windows::OVERLAY_CLASS);
    }

    #[test]
    fn only_the_mouse_answers_the_pill() {
        assert!(origin_is_person(IMO_HARDWARE));
        assert!(!origin_is_person(IMO_SYSTEM));
        // SendInput, and a click another process posted to the window.
        assert!(!origin_is_person(IMO_INJECTED));
        assert!(!origin_is_person(IMO_UNAVAILABLE));
        assert!(!origin_is_person(INPUT_MESSAGE_ORIGIN_ID(0x7F)));
    }

    /// poc_input_source.py against the overlay's own window procedure: a
    /// program posts WM_LBUTTONDOWN/UP to the window (what a click on the
    /// pill's Yes after SetCursorPos looks like). Both count as injected.
    #[test]
    fn a_posted_click_counts_as_injected() {
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap();
            let class = w!("HeffyOverlayTest");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                w!("probe"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .unwrap();
            EVENTS.with(|v| v.borrow_mut().clear());
            PostMessageW(Some(hwnd), WM_LBUTTONDOWN, WPARAM(1), LPARAM(0)).unwrap();
            PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), LPARAM(0)).unwrap();
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            let _ = DestroyWindow(hwnd);
        }
        let evs: Vec<Event> = EVENTS.with(|v| std::mem::take(&mut *v.borrow_mut()));
        let flags: Vec<bool> = evs
            .iter()
            .filter_map(|e| match e {
                Event::Down { injected } | Event::Up { injected } => Some(*injected),
                _ => None,
            })
            .collect();
        println!("posted click: {evs:?}");
        assert_eq!(flags, vec![true, true], "{evs:?}");
    }
}
