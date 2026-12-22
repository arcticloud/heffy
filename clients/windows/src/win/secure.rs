//! Password fields out of frames, the Windows reads (rules in
//! [`crate::secure`]): the focused element through UI Automation with short
//! timeouts on the capture thread, and a background scan of every window a
//! frame shows for IsPassword elements, kept per window. The windows are
//! scanned side by side, so a slow app holds up nobody but itself. Only
//! bounds are read, never a value.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use heffy_client_core::privacy::TargetBinding;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationCondition,
    IUIAutomationElement, TreeScope_Children, TreeScope_Descendants, UIA_BoundingRectanglePropertyId,
    UIA_IsPasswordPropertyId, UIA_NativeWindowHandlePropertyId,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow};
use windows::core::{IUnknown, Interface};

use super::probe;
use crate::secure::{self, Candidate, Focus, PasswordProp, SCAN_EVERY_MS, ScanWindow, Scanned, Seen};
use crate::winlist;

/// At most this many fields in one window; more fails its scan (it is blacked out).
const MAX_FIELDS: usize = 200;
/// UI Automation timeouts: a hung app costs its own rectangle, never the
/// session (N5). The focus is read on the capture thread; the scan threads
/// can wait longer, since a busy computer answers late and a scan that gave
/// up blacks the window out.
const TIMEOUT_MS: u32 = 300;
const SCAN_TIMEOUT_MS: u32 = 1000;
/// Scan threads: the first takes only the foreground window, so slow windows
/// behind it never keep it waiting; the others take any window.
const SCAN_THREADS: usize = 3;
/// An app's own frame around a web view is walked in at most this many steps
/// and this long ([`Query::around_web_views`]); past that the window is read
/// in one go like any other.
const MAX_STEPS: usize = 200;
const WALK_MS: u64 = 2000;

/// UI Automation clients made at the same moment on two threads of one
/// process can fail (E_FAIL from their first calls): made one at a time.
static MAKING: Mutex<()> = Mutex::new(());

fn client2(timeout_ms: u32) -> Option<IUIAutomation2> {
    let _one = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: COM is initialized on the calling thread; plain setters.
    unsafe {
        let uia: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        uia.SetConnectionTimeout(timeout_ms).ok()?;
        uia.SetTransactionTimeout(timeout_ms).ok()?;
        Some(uia)
    }
}

fn client() -> Option<IUIAutomation> {
    client2(TIMEOUT_MS)?.cast().ok()
}

/// The scan of one window: where it was, when its scan ended and how long it
/// took, the fields (None: the scan of it failed).
struct Entry {
    pid: u32,
    rect: [f64; 4],
    at: Instant,
    took: Duration,
    fields: Option<Vec<[f64; 4]>>,
}

/// A window to scan. `front`: it was the foreground window when it was asked for.
struct Want {
    window: ScanWindow,
    front: bool,
}

/// What the capture thread and the scan threads share: the scan of each
/// window, and what is still to be scanned.
#[derive(Default)]
struct Board {
    entries: HashMap<isize, Entry>,
    /// When a scan was last asked for.
    asked: Option<Instant>,
    /// What the newest request still wants, the most urgent first.
    todo: Vec<Want>,
    /// The windows the scan threads have in hand.
    busy: Vec<isize>,
    /// The mask is gone: the scan threads end.
    closed: bool,
}

impl Board {
    fn look(&self, now: Instant) -> impl Fn(isize) -> Option<Scanned> + '_ {
        move |h| {
            self.entries.get(&h).map(|e| Scanned {
                pid: e.pid,
                rect: e.rect,
                age_ms: now.saturating_duration_since(e.at).as_millis() as u64,
                took_ms: e.took.as_millis() as u64,
                fields: e.fields.clone(),
            })
        }
    }

    fn seen(&self, shown: &[ScanWindow], front: Option<isize>, now: Instant) -> Vec<Seen> {
        let look = self.look(now);
        shown
            .iter()
            .enumerate()
            .map(|(i, w)| secure::seen(i, w, front == Some(w.hwnd), look(w.hwnd).as_ref()))
            .collect()
    }

    /// Only the newest request counts: the foreground window first, then the
    /// ones a frame cannot use, then the ones that are due; topmost first
    /// within each. Windows no frame shows any more are forgotten.
    fn ask(&mut self, shown: &[ScanWindow], seen: &[Seen], front: Option<isize>, now: Instant) {
        self.asked = Some(now);
        self.entries.retain(|h, _| shown.iter().any(|w| w.hwnd == *h));
        let mut todo: Vec<(u8, Want)> = seen
            .iter()
            .zip(shown)
            .filter_map(|(s, w)| {
                let front = front == Some(w.hwnd);
                let rank = match s {
                    Seen::Pending | Seen::Due | Seen::Failed if front => 0,
                    Seen::Pending => 1,
                    Seen::Due | Seen::Retry => 2,
                    Seen::Fresh | Seen::Failed | Seen::TooMany => return None,
                };
                let window = w.clone();
                Some((rank, Want { window, front }))
            })
            .collect();
        todo.sort_by_key(|(rank, _)| *rank);
        self.todo = todo.into_iter().map(|(_, w)| w).collect();
    }

    /// The next window for a scan thread (`front_only`: the thread kept for
    /// the foreground window), never one that another thread has in hand.
    fn take(&mut self, front_only: bool) -> Option<Want> {
        let i = self
            .todo
            .iter()
            .position(|w| (w.front || !front_only) && !self.busy.contains(&w.window.hwnd))?;
        let want = self.todo.remove(i);
        self.busy.push(want.window.hwnd);
        Some(want)
    }

    /// What the scan of `w` found, `took` long and ended `now`.
    fn put(&mut self, w: &ScanWindow, found: Scan, took: Duration, now: Instant) {
        self.busy.retain(|h| *h != w.hwnd);
        // A newer request for the same window at the same place has its answer.
        self.todo
            .retain(|t| (t.window.hwnd, t.window.pid, t.window.rect) != (w.hwnd, w.pid, w.rect));
        match found {
            Scan::Gone => {
                self.entries.remove(&w.hwnd);
            }
            Scan::Fields(fields) => {
                self.entries.insert(
                    w.hwnd,
                    Entry {
                        pid: w.pid,
                        rect: w.rect,
                        at: now,
                        took,
                        fields,
                    },
                );
            }
        }
    }
}

/// The board, and a signal for every change on it.
struct Shared {
    board: Mutex<Board>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct SecureMask {
    uia: Option<IUIAutomation>,
    /// UIA's "not supported" marker, what ignoreDefault reads answer with.
    not_supported: Option<IUnknown>,
    shared: Arc<Shared>,
    /// At least one scan thread runs.
    scans: bool,
    /// The windows blacked out whole in the last frame, and a note for the
    /// log when that changed.
    blacked: Mutex<(Vec<isize>, Option<String>)>,
}

impl Drop for SecureMask {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.changed.notify_all();
    }
}

impl Default for SecureMask {
    fn default() -> Self {
        Self::new()
    }
}

fn foreground() -> Option<isize> {
    // SAFETY: a plain read.
    let h = unsafe { GetForegroundWindow() };
    (!h.0.is_null()).then_some(h.0 as isize)
}

/// The windows a frame shows, to be scanned (S9b): in Private mode the bound
/// app's windows; on the whole screen every visible window that meets
/// `region` ([`secure::screen_windows`]), this process's windows that are
/// kept out of capture and its overlays left out. Err holds the frame: the
/// window list could not be read.
pub fn frame_windows(target: Option<TargetBinding>, region: [f64; 4]) -> Result<Vec<ScanWindow>, String> {
    let raw = probe::try_raw_windows().ok_or(secure::HOLD_SCAN_FAILED)?;
    if let Some(t) = target {
        return Ok(winlist::window_infos(&raw, &probe::start_time)
            .into_iter()
            .filter(|(_, w)| w.owner == t)
            .map(|(hwnd, w)| ScanWindow {
                hwnd,
                pid: w.owner.pid,
                rect: w.rect,
                visible: vec![w.rect],
            })
            .collect());
    }
    let own = std::process::id();
    let candidates: Vec<Candidate> = raw.iter().filter_map(|w| candidate(w, own)).collect();
    Ok(secure::screen_windows(&candidates, region))
}

/// A window of a whole-screen frame, for the scan: every visible window but
/// this process's overlays (they hold no field) and its windows that Windows
/// keeps out of capture (they are in no frame, so opening or closing them
/// cannot hold a frame). This process's other windows (the panel, Settings)
/// are scanned, since "let the model see Heffy" puts them in frames, but
/// never cover anything: kept out of capture otherwise, what lies under them
/// is in the frame (AUDIT-R1 N9).
///
/// Trusting `excluded_from_capture` here is only safe when the pixels are
/// fresh: `WinCapture` checks the frame's compositor timestamp after every
/// affinity or visibility change, and `Guarded` holds a frame that cannot be
/// proven composed after that change (S8/S11c). A stale frame that still
/// shows an excluded Heffy window is then never sent (HELD).
fn candidate(w: &winlist::RawWindow, own: u32) -> Option<Candidate> {
    let ours = w.pid == own;
    (w.on_screen() && !winlist::is_overlay(&w.class, w.pid) && !(ours && w.excluded_from_capture)).then(|| Candidate {
        hwnd: w.hwnd,
        pid: w.pid,
        rect: w.rect(),
        covers: w.covers() && !ours,
    })
}

/// IsPassword with ignoreDefault: a provider that does not implement it
/// answers UIA's "not supported" marker instead of a default false.
fn password_prop(e: &IUIAutomationElement, not_supported: Option<&IUnknown>) -> PasswordProp {
    // SAFETY: a property read on this thread's client.
    let Ok(v) = (unsafe { e.GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, true) }) else {
        return PasswordProp::Unreadable;
    };
    classify(&v, not_supported)
}

fn classify(v: &VARIANT, not_supported: Option<&IUnknown>) -> PasswordProp {
    if v.vt() == VT_BOOL {
        return match bool::try_from(v) {
            Ok(true) => PasswordProp::Yes,
            Ok(false) => PasswordProp::No,
            Err(_) => PasswordProp::Unreadable,
        };
    }
    if v.vt() == VT_UNKNOWN
        && let (Ok(u), Some(ns)) = (IUnknown::try_from(v), not_supported)
        && u == *ns
    {
        return PasswordProp::NotSupported;
    }
    PasswordProp::Unreadable
}

impl SecureMask {
    /// On the capture thread (COM initialized by `win::init`). Without UI
    /// Automation every frame is held ([`secure::HOLD_NO_UIA`]).
    pub fn new() -> SecureMask {
        let shared = Arc::new(Shared {
            board: Mutex::new(Board::default()),
            changed: Condvar::new(),
        });
        let started = (0..SCAN_THREADS).filter(|i| {
            let shared = shared.clone();
            let front_only = *i == 0;
            std::thread::Builder::new()
                .name(format!("heffy-password-scan-{i}"))
                .spawn(move || scan_loop(&shared, front_only))
                .is_ok()
        });
        let scans = started.count() > 0;
        let uia = client();
        // SAFETY: a plain getter on the client just made.
        let not_supported = uia.as_ref().and_then(|u| unsafe { u.ReservedNotSupportedValue() }.ok());
        SecureMask {
            uia,
            not_supported,
            shared,
            scans,
            blacked: Mutex::new((Vec::new(), None)),
        }
    }

    /// What has keyboard focus. In Private mode only a focus in the bound
    /// app's window counts (nothing else is in its frames), decided by the
    /// element's process and by the owner of the foreground window
    /// ([`secure::focus_counts`]): WebView2 content in the target runs in
    /// another process.
    pub fn focus(&self, target: Option<TargetBinding>) -> Focus {
        let Some(uia) = &self.uia else {
            return Focus::Unknown(None);
        };
        // SAFETY: UIA client calls on this thread; reads of bounds and flags only.
        unsafe {
            let Ok(e) = uia.GetFocusedElement() else {
                return Focus::Unknown(None);
            };
            let front = GetForegroundWindow();
            if let Some(t) = target {
                let is_target = |pid: u32| match pid {
                    0 => None,
                    p if p != t.pid => Some(false),
                    p => probe::start_time(p).map(|time| time == t.start_time),
                };
                let element = e.CurrentProcessId().ok().and_then(|p| is_target(p as u32));
                let foreground = (!front.0.is_null())
                    .then(|| probe::owner_of(front).0)
                    .and_then(is_target);
                if !secure::focus_counts(element, foreground) {
                    return Focus::Plain;
                }
            }
            let prop = password_prop(&e, self.not_supported.as_ref());
            let control_type = e.CurrentControlType().ok().map(|c| c.0);
            let bounds = e.CurrentBoundingRectangle().ok().map(|r| {
                [
                    r.left as f64,
                    r.top as f64,
                    r.right as f64 - r.left as f64,
                    r.bottom as f64 - r.top as f64,
                ]
            });
            let mut is_password = secure::is_password(prop, control_type);
            // N4: a classic console's text is plain.
            if prop == PasswordProp::NotSupported
                && !front.0.is_null()
                && secure::plain_console(&probe::class_of(front.0 as isize), control_type)
            {
                is_password = Some(false);
            }
            secure::focus_of(is_password, bounds)
        }
    }

    /// A frame of `shown` is wanted soon: ask for the scans it would wait
    /// for. Never waits itself.
    pub fn ask(&self, shown: &[ScanWindow]) {
        if self.can_scan(shown) {
            drop(self.request(shown, foreground(), Instant::now()));
        }
    }

    fn can_scan(&self, shown: &[ScanWindow]) -> bool {
        self.scans && self.uia.is_some() && !shown.is_empty()
    }

    /// Ask for a scan of the windows in `shown` that are not scanned where
    /// they are now, or are due.
    fn request(&self, shown: &[ScanWindow], front: Option<isize>, now: Instant) -> MutexGuard<'_, Board> {
        let mut board = self.shared.lock();
        let seen = board.seen(shown, front, now);
        let recently = board
            .asked
            .is_some_and(|at| now.duration_since(at) < Duration::from_millis(SCAN_EVERY_MS));
        let due = seen.contains(&Seen::Due) || seen.contains(&Seen::Retry);
        if seen.contains(&Seen::Pending) || (due && !recently) {
            board.ask(shown, &seen, front, now);
            self.shared.changed.notify_all();
        }
        board
    }

    /// Before a frame of `shown` is taken: ask for the scans it needs, and
    /// wait for the windows a frame cannot use yet ([`secure::wait_left`],
    /// N1). A window scanned in the meantime wakes the wait at once.
    pub fn settle(&self, shown: &[ScanWindow]) {
        if !self.can_scan(shown) {
            return;
        }
        let front = foreground();
        let first = shown.iter().position(|w| front == Some(w.hwnd));
        let started = Instant::now();
        let mut board = self.request(shown, front, started);
        loop {
            let now = Instant::now();
            let waited = now.duration_since(started).as_millis() as u64;
            let Some(left) = secure::wait_left(&board.seen(shown, front, now), first, waited) else {
                return;
            };
            board = self
                .shared
                .changed
                .wait_timeout(board, Duration::from_millis(left))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// The rects to black out of a frame showing `shown` ([`frame_windows`]),
    /// taken between the `before` and `after` focus reads, or why it is held:
    /// the password fields of every window scanned where it is now, and the
    /// visible parts of every window that is not (N5).
    pub fn verdict(&self, shown: &[ScanWindow], before: Focus, after: Focus) -> Result<Vec<[f64; 4]>, String> {
        if self.uia.is_none() {
            return Err(secure::HOLD_NO_UIA.into());
        }
        let front = foreground();
        let board = self.shared.lock();
        let (rects, whole) = secure::scan_rects(shown, front, &board.look(Instant::now()));
        drop(board);
        let mut b = self.blacked.lock().unwrap_or_else(|e| e.into_inner());
        if b.0 != whole {
            let classes: Vec<String> = whole.iter().map(|h| probe::class_of(*h)).collect();
            b.1 = Some(if whole.is_empty() {
                "password scan: every window in the frame is checked again".into()
            } else {
                format!(
                    "password scan: blacked out, not checked in time or could not be checked: {}",
                    classes.join(", ")
                )
            });
            b.0 = whole;
        }
        drop(b);
        secure::verdict(&[before, after], rects).map_err(str::to_string)
    }

    /// A log line when the windows blacked out whole changed since the last
    /// time it was asked.
    pub fn take_note(&self) -> Option<String> {
        self.blacked.lock().unwrap_or_else(|e| e.into_inner()).1.take()
    }
}

/// One scan thread: takes window after window off the board until the mask is gone.
fn scan_loop(shared: &Shared, front_only: bool) {
    // SAFETY: this thread's own COM apartment, for its lifetime.
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return;
    }
    // Tried a few times: without these threads every window is blacked out.
    let mut made = None;
    for _ in 0..10 {
        if let Some(uia) = client2(SCAN_TIMEOUT_MS)
            && let Ok(query) = Query::new(&uia)
        {
            made = Some((uia, query));
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let Some((uia, query)) = made else {
        return;
    };
    loop {
        let want = {
            let mut board = shared.lock();
            loop {
                if board.closed {
                    return;
                }
                if let Some(want) = board.take(front_only) {
                    break want;
                }
                board = shared.changed.wait(board).unwrap_or_else(|e| e.into_inner());
            }
        };
        let at = Instant::now();
        let found = query.window(&uia, want.window.hwnd);
        let now = Instant::now();
        shared.lock().put(&want.window, found, now.duration_since(at), now);
        shared.changed.notify_all();
    }
}

/// What the scan of one window found.
enum Scan {
    /// The window closed meanwhile.
    Gone,
    /// Its password fields; None: they could not be read (an error, a
    /// timeout, a field without bounds, more than [`MAX_FIELDS`]).
    Fields(Option<Vec<[f64; 4]>>),
}

/// The conditions and cache requests one scan thread reuses.
struct Query {
    password: IUIAutomationCondition,
    any: IUIAutomationCondition,
    /// Bounds only.
    bounds: IUIAutomationCacheRequest,
    /// One step through an app's own frame: bounds, IsPassword, the window handle.
    step: IUIAutomationCacheRequest,
}

/// Chromium's own windows: a browser's, an Electron app's, a web view's.
fn is_chromium(h: HWND) -> bool {
    probe::class_name(h).starts_with("Chrome_WidgetWin")
}

/// An app's own window with a web view (WebView2) in it: WhatsApp, Teams.
/// Not a browser, nor an app that is a web page as a whole.
fn hosts_web_view(h: HWND) -> bool {
    !is_chromium(h) && probe::children(h).into_iter().any(is_chromium)
}

fn rect_of(r: RECT) -> [f64; 4] {
    [
        r.left as f64,
        r.top as f64,
        r.right as f64 - r.left as f64,
        r.bottom as f64 - r.top as f64,
    ]
}

impl Query {
    fn new(uia: &IUIAutomation) -> windows::core::Result<Query> {
        let _one = MAKING.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: UIA client calls on this thread's client.
        unsafe {
            let password = uia.CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(true))?;
            let any = uia.CreateTrueCondition()?;
            let bounds = uia.CreateCacheRequest()?;
            bounds.AddProperty(UIA_BoundingRectanglePropertyId)?;
            let step = uia.CreateCacheRequest()?;
            step.AddProperty(UIA_BoundingRectanglePropertyId)?;
            step.AddProperty(UIA_IsPasswordPropertyId)?;
            step.AddProperty(UIA_NativeWindowHandlePropertyId)?;
            Ok(Query {
                password,
                any,
                bounds,
                step,
            })
        }
    }

    /// Every IsPassword element in one window: bounds only.
    fn window(&self, uia: &IUIAutomation, raw: isize) -> Scan {
        let h = probe::hwnd(raw);
        let fields = if hosts_web_view(h) {
            self.around_web_views(uia, h)
        } else {
            None
        };
        match fields.or_else(|| self.under(uia, h)) {
            Some(fields) => Scan::Fields(Some(fields)),
            // SAFETY: a plain check of a handle.
            None if !unsafe { IsWindow(Some(h)) }.as_bool() => Scan::Gone,
            None => Scan::Fields(None),
        }
    }

    /// The password fields under one window handle, read in one go. None:
    /// they could not be read, or there are more than [`MAX_FIELDS`].
    fn under(&self, uia: &IUIAutomation, h: HWND) -> Option<Vec<[f64; 4]>> {
        // SAFETY: UIA client calls on this thread's client; bounds only.
        unsafe {
            let root = uia.ElementFromHandle(h).ok()?;
            let found = root
                .FindAllBuildCache(TreeScope_Descendants, &self.password, &self.bounds)
                .ok()?;
            let n = found.Length().ok()?;
            if n as usize > MAX_FIELDS {
                return None;
            }
            (0..n)
                .map(|i| {
                    found
                        .GetElement(i)
                        .and_then(|e| e.CachedBoundingRectangle())
                        .ok()
                        .map(rect_of)
                })
                .collect()
        }
    }

    /// The password fields of an app's window with web views in it (WhatsApp,
    /// Teams and other WinUI apps around WebView2). Read in one go, every
    /// element of the page goes through the app's process one by one: 440
    /// elements took 4.7 s. The page itself answers in 50 ms, so every page is
    /// asked directly and the app's own frame, a few buttons, is walked
    /// without entering them. None: read the window in one go after all.
    fn around_web_views(&self, uia: &IUIAutomation, h: HWND) -> Option<Vec<[f64; 4]>> {
        let started = Instant::now();
        let mut out = Vec::new();
        let mut pages: Vec<HWND> = Vec::new();
        // SAFETY: UIA client calls on this thread's client; bounds, flags and handles only.
        unsafe {
            let mut todo = vec![uia.ElementFromHandle(h).ok()?];
            let mut steps = 0;
            while let Some(e) = todo.pop() {
                steps += 1;
                if steps > MAX_STEPS || started.elapsed() > Duration::from_millis(WALK_MS) {
                    return None;
                }
                let found = e.FindAllBuildCache(TreeScope_Children, &self.any, &self.step).ok()?;
                for i in 0..found.Length().ok()? {
                    let child = found.GetElement(i).ok()?;
                    let own = child.CachedNativeWindowHandle().ok()?;
                    if !own.0.is_null() && is_chromium(own) {
                        if !pages.contains(&own) {
                            out.extend(self.under(uia, own)?);
                            pages.push(own);
                        }
                        continue;
                    }
                    if child.CachedIsPassword().ok()?.as_bool() {
                        out.push(rect_of(child.CachedBoundingRectangle().ok()?));
                    }
                    todo.push(child);
                }
            }
        }
        (out.len() <= MAX_FIELDS).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UIA's "not supported" marker is told apart from a real false, and
    /// anything else is unreadable.
    #[test]
    fn ignore_default_answers_are_classified() {
        // SAFETY: this test thread's own apartment.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let uia = client().expect("UI Automation");
        // SAFETY: a plain getter.
        let ns = unsafe { uia.ReservedNotSupportedValue() }.unwrap();
        assert_eq!(classify(&VARIANT::from(true), Some(&ns)), PasswordProp::Yes);
        assert_eq!(classify(&VARIANT::from(false), Some(&ns)), PasswordProp::No);
        assert_eq!(
            classify(&VARIANT::from(ns.clone()), Some(&ns)),
            PasswordProp::NotSupported
        );
        assert_eq!(classify(&VARIANT::from(ns.clone()), None), PasswordProp::Unreadable);
        assert_eq!(classify(&VARIANT::default(), Some(&ns)), PasswordProp::Unreadable);
        assert_eq!(classify(&VARIANT::from(1i32), Some(&ns)), PasswordProp::Unreadable);
    }

    /// N1, N5: the first frame after a pause waits (bounded) for the scan of
    /// the windows it shows instead of being held; the next frame of the same
    /// windows needs no wait (the scans are kept per window). Read only: the
    /// IsPassword flags and bounds of this desktop's windows.
    #[test]
    fn the_first_frame_after_a_pause_waits_for_its_scan() {
        // SAFETY: this test thread's own apartment.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mask = SecureMask::new();
        let region = [-100_000.0, -100_000.0, 200_000.0, 200_000.0];
        let shown = frame_windows(None, region).expect("the window list");
        let started = Instant::now();
        mask.settle(&shown);
        let waited = started.elapsed();
        let v = mask.verdict(&shown, Focus::Plain, Focus::Plain);
        let front = foreground();
        let seen = mask.shared.lock().seen(&shown, front, Instant::now());
        eprintln!("waited {waited:?} for {} windows: {seen:?}", shown.len());
        assert!(waited < Duration::from_millis(secure::FRONT_WAIT_MS + 200));
        assert!(v.is_ok(), "a scan never holds the whole frame: {v:?}");
        if waited < Duration::from_millis(secure::OTHERS_WAIT_MS) {
            assert!(!seen.contains(&Seen::Pending), "every window scanned");
        }
        let again = Instant::now();
        mask.settle(&shown);
        assert!(
            again.elapsed() < Duration::from_millis(100) || seen.contains(&Seen::Pending),
            "the same windows again: no new wait ({:?})",
            again.elapsed()
        );
    }

    /// AUDIT-R1 N9: Heffy's own panel is scanned (it is in frames when the
    /// user lets the model see Heffy) but never hides what is under it (it
    /// is kept out of capture otherwise); its overlays are left out.
    #[test]
    fn heffy_s_own_windows_are_scanned_and_cover_nothing() {
        let me = std::process::id();
        let w = |pid: u32, class: &str| winlist::RawWindow {
            hwnd: 1,
            pid,
            visible: true,
            exact: true,
            bounds: [0, 0, 800, 600],
            class: class.into(),
            ..Default::default()
        };
        assert_eq!(candidate(&w(me, "HeffyPanel"), me).map(|c| c.covers), Some(false));
        assert_eq!(candidate(&w(me + 1, "Notepad"), me).map(|c| c.covers), Some(true));
        assert_eq!(candidate(&w(me, winlist::OVERLAY_CLASS), me), None);
        let mut hidden = w(me + 1, "Notepad");
        hidden.visible = false;
        assert_eq!(candidate(&hidden, me), None);
        // Kept out of capture by WDA_EXCLUDEFROMCAPTURE: not in a frame, so
        // its closing (the confirmation panel) cannot fail the window check.
        let mut out = w(me, "HeffyPanel");
        out.excluded_from_capture = true;
        assert_eq!(candidate(&out, me), None);
        let mut seen = w(me, "HeffyPanel");
        seen.excluded_from_capture = false;
        assert_eq!(candidate(&seen, me).map(|c| c.hwnd), Some(1));
    }

    fn window(hwnd: isize, x: f64) -> ScanWindow {
        let rect = [x, 0.0, 800.0, 600.0];
        ScanWindow {
            hwnd,
            pid: 10,
            rect,
            visible: vec![rect],
        }
    }

    /// One slow window (3) is in hand for seconds. The window in use has a
    /// thread of its own, and the other thread goes on with the rest.
    #[test]
    fn a_slow_window_holds_up_nobody_but_itself() {
        let now = Instant::now();
        let shown = [window(1, 0.0), window(2, 0.0), window(3, 0.0), window(4, 0.0)];
        let quick = Duration::from_millis(50);
        let mut board = Board::default();
        let seen = board.seen(&shown, Some(2), now);
        assert_eq!(seen, [Seen::Pending; 4]);
        board.ask(&shown, &seen, Some(2), now);
        assert_eq!(
            board.take(true).map(|w| w.window.hwnd),
            Some(2),
            "the window in use first"
        );
        assert!(board.take(true).is_none(), "its thread waits for the next one in use");
        assert_eq!(board.take(false).map(|w| w.window.hwnd), Some(1));
        assert_eq!(board.take(false).map(|w| w.window.hwnd), Some(3), "the slow one");
        board.put(&shown[0], Scan::Fields(Some(vec![])), quick, now);
        board.put(&shown[1], Scan::Fields(Some(vec![])), quick, now);
        assert_eq!(board.take(false).map(|w| w.window.hwnd), Some(4), "the rest goes on");
        board.put(&shown[3], Scan::Fields(None), quick, now);

        // The next frame: the slow one is still in hand and never taken twice.
        let later = now + Duration::from_millis(1100);
        let seen = board.seen(&shown, Some(2), later);
        assert_eq!(seen, [Seen::Fresh, Seen::Pending, Seen::Pending, Seen::Failed]);
        board.ask(&shown, &seen, Some(2), later);
        assert_eq!(
            board.take(false).map(|w| w.window.hwnd),
            Some(2),
            "any thread takes the one in use"
        );
        assert!(board.take(false).is_none(), "window 3 is in hand already");
        board.put(&shown[1], Scan::Fields(Some(vec![])), quick, later);

        // Done after 4.7 s: that also answers the newer request, and it is
        // used long enough for the next scan to be there in time.
        let end = later + Duration::from_millis(3600);
        let took = Duration::from_millis(4700);
        board.put(&shown[2], Scan::Fields(Some(vec![])), took, end);
        assert!(board.take(false).is_none());
        let at = |ms| end + Duration::from_millis(ms);
        assert_eq!(board.seen(&shown, Some(2), at(10_000))[2], Seen::Fresh);
        assert_eq!(board.seen(&shown, Some(2), at(20_000))[2], Seen::Due);
        assert_eq!(board.seen(&shown, Some(2), at(30_000))[2], Seen::Pending);

        // It moved while it was in hand: the old answer is not for the new place.
        let moved = [window(3, 50.0)];
        let seen = board.seen(&moved, None, end);
        assert_eq!(seen, [Seen::Pending]);
        board.ask(&moved, &seen, None, end);
        let want = board.take(false).expect("asked for again");
        let moved_on = [window(3, 90.0)];
        let seen = board.seen(&moved_on, None, end);
        board.ask(&moved_on, &seen, None, end);
        assert!(board.take(false).is_none());
        board.put(&want.window, Scan::Fields(Some(vec![])), quick, end);
        assert_eq!(
            board.take(false).map(|w| w.window.rect[0]),
            Some(90.0),
            "asked again where it is now"
        );

        // Closed meanwhile: forgotten.
        board.put(&moved_on[0], Scan::Gone, quick, end);
        assert!(board.entries.is_empty() && board.busy.is_empty() && board.todo.is_empty());
    }

    /// The scan of this desktop's visible windows (read only: IsPassword and
    /// bounds), window by window; prints how long each took. A window with
    /// web views in it is read around them and in one go: the same fields.
    #[test]
    fn a_window_around_a_web_view_gives_the_same_fields_either_way() {
        // SAFETY: this test thread's own apartment.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let uia = client2(SCAN_TIMEOUT_MS).expect("UI Automation");
        let query = Query::new(&uia).expect("a query");
        let region = [-100_000.0, -100_000.0, 200_000.0, 200_000.0];
        for w in &frame_windows(None, region).expect("the window list") {
            let at = Instant::now();
            let found = match query.window(&uia, w.hwnd) {
                Scan::Gone => "gone".to_string(),
                Scan::Fields(None) => "failed".to_string(),
                Scan::Fields(Some(f)) => format!("{} fields", f.len()),
            };
            eprintln!("{:>8?} {:?}: {found}", at.elapsed(), probe::class_of(w.hwnd));
            let h = probe::hwnd(w.hwnd);
            if !hosts_web_view(h) {
                continue;
            }
            let at = Instant::now();
            let around = query.around_web_views(&uia, h);
            let quick = at.elapsed();
            let whole = query.under(&uia, h);
            let slow = at.elapsed() - quick;
            eprintln!("         a web view in it: around it {quick:?} ({around:?}), in one go {slow:?} ({whole:?})");
            if let (Some(around), Some(whole)) = (around, whole) {
                assert!(around.iter().all(|r| whole.contains(r)) && whole.iter().all(|r| around.contains(r)));
            }
        }
    }
}
