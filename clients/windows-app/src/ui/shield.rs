//! Heffy's own windows are visible to ordinary screenshots (Win+Shift+S, OBS,
//! Snipping Tool) almost all the time: they only go out of screen capture
//! (`WDA_EXCLUDEFROMCAPTURE`) while the agent is grabbing a frame for the
//! model, unless the user lets the model see Heffy. When Windows refuses to
//! hide a window on screen for that grab, the window would show in the frame,
//! and a page could then lead the agent to its Settings or its Yes. So frames
//! are held: the capture refuses to grab while such a window shows, and the
//! session's frame-hold report (S8) tells the user why and ends the task if it
//! lasts (S11c).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use heffy_client_core::backend::{Capture, Frame};
use heffy_client_core::privacy::{CapturePlan, TargetBinding, WindowInfo};
use heffy_client_core::protocol::DisplayInfo;

/// Why frames are held, as the panel and `client.state` say it.
pub const HELD: &str = "Heffy could not hide its own window from screen capture, so no frames go to the model.";
const MENU: &str = "Heffy's tray menu is open. Close it to resume screen capture.";

/// Windows creates the tray popup itself. Its lifetime can fit entirely
/// inside one grab, so compare generations as well as checking visibility.
#[derive(Debug, Default)]
struct Menus {
    open: usize,
    generation: u64,
}

impl Menus {
    fn begin(&mut self) {
        self.open += 1;
        self.generation = self.generation.wrapping_add(1);
    }

    fn snapshot(&self) -> Result<u64, String> {
        if self.open != 0 {
            Err(MENU.into())
        } else {
            Ok(self.generation)
        }
    }
}

pub struct TrayMenu(());

pub fn tray_menu() -> TrayMenu {
    lock().menus.begin();
    TrayMenu(())
}

impl Drop for TrayMenu {
    fn drop(&mut self) {
        lock().menus.open -= 1;
    }
}

/// The windows Windows would not hide from capture.
#[derive(Debug, Default)]
pub struct Shield {
    open: HashSet<isize>,
    menus: Menus,
    /// Heffy's windows: true when the person lets the model see Heffy
    /// (`see_heffy`), so it need not be hidden during a grab.
    windows: HashMap<isize, bool>,
    /// Windows currently out of capture, as Windows applied it.
    hidden: HashSet<isize>,
    /// Windows whose `forget` was asked while the HWND may still exist
    /// (before `DestroyWindow` returned). They stay tracked and keep any
    /// refusal until a visibility check confirms they are gone.
    closing: HashSet<isize>,
    /// Grabs in progress (normally 0 or 1).
    grabbing: usize,
    /// The last moment a Heffy window was shown, hidden or destroyed, as
    /// the app told us (`note_changed`): frames composed before it may still
    /// show Heffy.
    changed_at: Option<Instant>,
    /// Screen visibility seen at the last grab, to catch a window that went
    /// from visible to hidden between two grabs.
    seen_visible: HashMap<isize, bool>,
    /// Bumped by every window-side change (`track`, `report`/`apply`,
    /// `forget`, `note_changed`), so a grab can detect a change that landed
    /// while it was taking the frame and hold that frame (S8/S11c).
    generation: u64,
}

impl Shield {
    /// A window-side change happened: a frame taken across it is not proven
    /// to describe the current state.
    fn bump(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// The current window-change generation, for a grab to compare after it
    /// has the frame (like the tray menu's generation).
    fn version(&self) -> u64 {
        self.generation
    }

    /// What setting a window's affinity did: `hide` asked to keep it out
    /// of capture, `ok` says Windows did.
    pub fn report(&mut self, hwnd: isize, hide: bool, ok: bool) {
        self.bump();
        if hide && !ok {
            self.open.insert(hwnd);
        } else {
            self.open.remove(&hwnd);
        }
    }

    /// Tracks one of Heffy's windows and answers whether it must be hidden
    /// from capture right now (only during a grab, and only when the model
    /// may not see Heffy).
    pub fn track(&mut self, hwnd: isize, visible_to_model: bool) -> bool {
        self.bump();
        let new = self.windows.insert(hwnd, visible_to_model).is_none();
        if new {
            // A new window (or a reused handle) has no state left over from
            // a closing window with the same handle.
            self.closing.remove(&hwnd);
            self.hidden.remove(&hwnd);
            self.open.remove(&hwnd);
        }
        // A new window has no known screen visibility yet; its first change
        // is stamped by note_changed or begin_grab.
        self.seen_visible.remove(&hwnd);
        self.should_hide(visible_to_model)
    }

    /// Forgets a window Heffy is closing, so a reused handle is never taken
    /// for one of ours. The HWND can still be visible until `DestroyWindow`
    /// returns: keep it tracked (and its refusal) until a grab or `held`
    /// confirms it is gone, so a grab starting during the close still hides
    /// it and cannot take a frame with it on screen.
    pub fn forget(&mut self, hwnd: isize) {
        self.seen_visible.remove(&hwnd);
        if self.windows.contains_key(&hwnd) {
            self.bump();
            self.closing.insert(hwnd);
        } else {
            self.forget_gone(hwnd);
        }
    }

    /// Forgets a window only once it is confirmed gone (after
    /// `DestroyWindow`).
    fn forget_gone(&mut self, hwnd: isize) {
        self.bump();
        self.windows.remove(&hwnd);
        self.hidden.remove(&hwnd);
        self.open.remove(&hwnd);
        self.seen_visible.remove(&hwnd);
        self.closing.remove(&hwnd);
    }

    /// Records that one of Heffy's windows changed on screen at `at` (shown,
    /// hidden or destroyed). The next grab must use a frame the compositor
    /// rendered after this moment, or hold it (S8/S11c).
    pub fn note_changed_at(&mut self, at: Instant) {
        self.bump();
        self.changed_at = Some(self.changed_at.map_or(at, |t| t.max(at)));
    }

    /// A grab is starting: hide `hide`, and say at which moment the screen
    /// for capture changed (None: nothing visible changed). `visible` is
    /// screen visibility, `apply` sets affinity, `now` stamps a change we
    /// only notice now (a window already hidden before this grab).
    fn begin(
        &mut self,
        hide: Vec<isize>,
        mut visible: impl FnMut(isize) -> Option<bool>,
        mut apply: impl FnMut(&mut Shield, isize),
        mut now: impl FnMut() -> Instant,
    ) -> Option<Instant> {
        let mut changed_at = self.changed_at.take();
        for h in hide {
            let on_screen = visible(h);
            if self.closing.contains(&h) && on_screen.is_none() {
                // The closing window is confirmed gone; drop it and its
                // refusal so a reused handle cannot inherit either.
                self.bump();
                self.windows.remove(&h);
                self.hidden.remove(&h);
                self.open.remove(&h);
                self.seen_visible.remove(&h);
                self.closing.remove(&h);
                continue;
            }
            // A live hidden window (`Some(false)`) is not gone: keep tracking
            // and hiding it, so it cannot return on screen unnoticed.
            let was_visible = on_screen.unwrap_or(false);
            let already_hidden = self.hidden.contains(&h);
            let seen = self.seen_visible.insert(h, was_visible);
            apply(self, h);
            // Visible to hidden between two grabs, with no affinity change
            // (`changed` used to be false): a frame from before the hide may
            // still show Heffy. Keep the exact moment the app told us when
            // it did; otherwise stamp it now (conservative, holds more).
            if seen == Some(true) && !was_visible && changed_at.is_none() {
                changed_at = Some(now());
            }
            if was_visible && !already_hidden {
                let at = now();
                changed_at = Some(changed_at.map_or(at, |t| t.max(at)));
            }
        }
        // An apply that found the shield's cache wrong (Windows held another
        // affinity than the shield believed) stamps the change itself; merge
        // it, so THIS grab, not the next one, demands the fresh frame.
        if let Some(at) = self.changed_at.take() {
            changed_at = Some(changed_at.map_or(at, |t| t.max(at)));
        }
        changed_at
    }

    fn should_hide(&self, visible_to_model: bool) -> bool {
        self.grabbing > 0 && !visible_to_model
    }

    /// Starts a grab: the windows the model may not see must be hidden.
    fn start_grab(&mut self) -> Vec<isize> {
        self.bump();
        self.grabbing += 1;
        if self.grabbing == 1 {
            self.windows
                .iter()
                .filter(|(_, allowed)| !**allowed)
                .map(|(&h, _)| h)
                .collect()
        } else {
            Vec::new()
        }
    }

    /// Ends a grab: every tracked window is visible to capture again for
    /// ordinary screenshots.
    fn end_grab(&mut self) -> Vec<isize> {
        self.bump();
        self.grabbing = self.grabbing.saturating_sub(1);
        if self.grabbing == 0 {
            self.open.clear();
            self.windows.keys().copied().collect()
        } else {
            Vec::new()
        }
    }

    /// One shield transaction (owner bug 4, review): every window's
    /// permission is updated and its affinity applied while the shield stays
    /// locked, so a grab that starts during the change sees the finished
    /// policy, not a mix of the old and the new one. `apply_one` really sets
    /// the affinity (the free `apply` does it and does the bookkeeping).
    /// Answers the keys whose affinity really changed, for the WebView
    /// refresh; failures are reported and never stop the other windows.
    #[cfg(windows)]
    fn set_all(
        &mut self,
        keys: &[isize],
        see: bool,
        mut apply_one: impl FnMut(isize, bool, &mut Shield) -> Result<(), String>,
    ) -> Vec<isize> {
        let mut changed = Vec::new();
        let mut visible_change = false;
        for &key in keys {
            let hide = self.track(key, see);
            let was_hidden = self.hidden.contains(&key);
            let on_screen = visible(key);
            match apply_one(key, hide, self) {
                Ok(()) if hide != was_hidden => {
                    changed.push(key);
                    visible_change |= on_screen == Some(true);
                }
                Err(e) => eprintln!("heffy: {e}"),
                _ => {}
            }
        }
        if visible_change {
            self.note_changed_at(Instant::now());
        }
        changed
    }

    /// Why frames must be held now: a window that should be out of capture
    /// is not and shows. `shows(hwnd)` is None for a window that is gone.
    pub fn held(&mut self, shows: impl Fn(isize) -> Option<bool>) -> Option<&'static str> {
        let gone: Vec<isize> = self.closing.iter().copied().filter(|h| shows(*h).is_none()).collect();
        for h in gone {
            // Confirmed gone: no refusal is needed, and a reused handle will
            // start clean. Do not bump the generation here: `held` is a read
            // check, and a frame taken before this cleanup is still safe.
            self.closing.remove(&h);
            self.windows.remove(&h);
            self.hidden.remove(&h);
            self.open.remove(&h);
            self.seen_visible.remove(&h);
        }
        let mut held = false;
        self.open.retain(|h| match shows(*h) {
            None => false,
            Some(visible) => {
                held |= visible;
                true
            }
        });
        held.then_some(HELD)
    }
}

/// The affinity values Windows uses for capture exclusion
/// (`WDA_EXCLUDEFROMCAPTURE`) and the ordinary state (`WDA_NONE`), as the
/// raw numbers `GetWindowDisplayAffinity` answers.
const WDA_EXCLUDE_VALUE: u32 = 0x11;
const WDA_NONE_VALUE: u32 = 0;

/// What Windows really holds for one of Heffy's windows: the raw affinity
/// value, or `None` when the window is gone or the read was refused.
#[cfg(windows)]
fn real_affinity(hwnd: isize) -> Option<u32> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowDisplayAffinity;
    let mut aff = 0u32;
    // SAFETY: a plain read; a stale handle just makes the call fail.
    let r = unsafe { GetWindowDisplayAffinity(HWND(hwnd as *mut _), &mut aff) };
    r.ok().map(|_| aff)
}

/// Really asks Windows for a window's display affinity.
#[cfg(windows)]
fn real_set(hwnd: isize, hide: bool) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};
    let aff = if hide { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
    // SAFETY: a plain call on a window of this process (a gone window just
    // makes the call fail).
    unsafe { SetWindowDisplayAffinity(HWND(hwnd as *mut _), aff) }.map_err(|e| format!("SetWindowDisplayAffinity: {e}"))
}

fn global() -> &'static Mutex<Shield> {
    static S: OnceLock<Mutex<Shield>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Shield::default()))
}

fn lock() -> std::sync::MutexGuard<'static, Shield> {
    global().lock().unwrap_or_else(|p| p.into_inner())
}

/// Bumped whenever Windows really changes a Heffy window's display affinity.
/// The UI thread reads it to tell WebView2 hosts to refresh (a WebView2
/// window whose affinity was set again can stop painting otherwise).
static AFFINITY_EPOCH: AtomicU64 = AtomicU64::new(0);

/// How many display affinity changes Windows really made for Heffy's windows.
pub fn affinity_epoch() -> u64 {
    AFFINITY_EPOCH.load(Ordering::Acquire)
}

/// One display-affinity decision over injected Windows calls (`actual`
/// reads a window's real affinity, `set` sets it, `visible` says whether
/// the window is on screen). The shield's cached state is NOT proof of what
/// Windows holds: the `SetWindowDisplayAffinity` call is skipped only when
/// a read of the real affinity agrees with the cache (a WebView2 host
/// whose affinity is set again can stop painting). When exclusion cannot
/// be established - the cache is stale, the read is refused and the real
/// call fails - the failure is recorded as a refusal that holds frames
/// (S11c, fail closed), never assumed away. When Windows is really moved
/// into the exclusion while the window shows on screen, the change is
/// stamped so the next grab demands a frame composed after it (S8/S11c);
/// a restore is never stamped, because a frame made while the window was
/// excluded shows less of Heffy, never more.
///
/// Microsoft documents layered windows as a prerequisite for
/// `GetWindowDisplayAffinity`, and Heffy's WebView hosts are non-layered,
/// so a refused read alone is not proof of a stale state. When the cache
/// agrees that the window is already in the ordinary state and the read is
/// refused, repeating the `WDA_NONE` write is exactly the redundant
/// affinity operation that made a WebView2 host stop painting (owner bug
/// 4) and it restores nothing, so that write is skipped; exclusion is
/// different - protection must be established for real, so Windows is
/// always asked and a failure stays a refusal (fail closed).
fn apply_with(
    hwnd: isize,
    hide: bool,
    s: &mut Shield,
    actual: &mut impl FnMut(isize) -> Option<u32>,
    set: &mut impl FnMut(isize, bool) -> Result<(), String>,
    visible: &mut impl FnMut(isize) -> Option<bool>,
) -> Result<(), String> {
    let want = if hide { WDA_EXCLUDE_VALUE } else { WDA_NONE_VALUE };
    let cached = s.hidden.contains(&hwnd) == hide;
    let read = actual(hwnd);
    if cached && read == Some(want) {
        s.report(hwnd, hide, true);
        return Ok(());
    }
    // A non-layered window can refuse the read even when Windows already
    // holds the ordinary affinity; writing `WDA_NONE` again then only
    // repeats the call that stops a WebView2 host from painting.
    if !hide && cached && read.is_none() {
        s.report(hwnd, hide, true);
        return Ok(());
    }
    let Err(e) = set(hwnd, hide) else {
        s.report(hwnd, hide, true);
        if hide {
            s.hidden.insert(hwnd);
        } else {
            s.hidden.remove(&hwnd);
        }
        AFFINITY_EPOCH.fetch_add(1, Ordering::Release);
        if hide && visible(hwnd) == Some(true) {
            s.note_changed_at(Instant::now());
        }
        return Ok(());
    };
    s.report(hwnd, hide, false);
    Err(e)
}

#[cfg(windows)]
fn apply(hwnd: isize, hide: bool, s: &mut Shield) -> Result<(), String> {
    let mut get = real_affinity;
    let mut put = real_set;
    let mut vis = visible;
    apply_with(hwnd, hide, s, &mut get, &mut put, &mut vis)
}

#[cfg(not(windows))]
fn apply(hwnd: isize, hide: bool, s: &mut Shield) -> Result<(), String> {
    s.report(hwnd, hide, true);
    if hide {
        s.hidden.insert(hwnd);
    } else {
        s.hidden.remove(&hwnd);
    }
    AFFINITY_EPOCH.fetch_add(1, Ordering::Release);
    Ok(())
}

#[cfg(windows)]
fn visible(hwnd: isize) -> Option<bool> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{IsWindow, IsWindowVisible};
    let h = HWND(hwnd as *mut _);
    // SAFETY: plain reads; a stale handle reads as gone.
    unsafe { IsWindow(Some(h)).as_bool().then(|| IsWindowVisible(h).as_bool()) }
}

#[cfg(not(windows))]
fn visible(_: isize) -> Option<bool> {
    None
}

/// Tracks `hwnd` as one of Heffy's windows. `visible` is `see_heffy`:
/// true means the model may see Heffy even in frames. Outside a grab every
/// window is visible to capture; during a grab the others are hidden.
#[cfg(windows)]
pub fn set_affinity(hwnd: windows::Win32::Foundation::HWND, see: bool) -> Result<(), String> {
    let key = hwnd.0 as isize;
    let mut s = lock();
    let hide = s.track(key, see);
    let was_hidden = s.hidden.contains(&key);
    let result = apply(key, hide, &mut s);
    // A mid-grab change of `see_heffy` (or a new window tracked) can
    // change what capture may show; the next frame must be composed after it.
    if hide != was_hidden && visible(key) == Some(true) {
        s.note_changed_at(Instant::now());
    }
    result
}

/// One shield transaction for the "Let the model see Heffy" toggle for the
/// whole shell: every of Heffy's top-level windows gets its permission and
/// its affinity inside one lock hold, so a capture that starts during the
/// change sees the finished policy, never a mix of the old and the new one
/// (owner bug 4, review). Answers the HWNDs whose affinity Windows really
/// changed, so their WebViews can be refreshed.
#[cfg(windows)]
pub fn set_all(hwnds: &[windows::Win32::Foundation::HWND], see: bool) -> Vec<isize> {
    let keys: Vec<isize> = hwnds.iter().map(|h| h.0 as isize).collect();
    lock().set_all(&keys, see, apply)
}

#[cfg(windows)]
fn window_alive(hwnd: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::IsWindow;
    // SAFETY: plain read; a stale handle reads as gone.
    unsafe { IsWindow(Some(HWND(hwnd as *mut _))).as_bool() }
}

#[cfg(not(windows))]
fn window_alive(_: isize) -> bool {
    false
}

/// Forgets a window Heffy destroyed. Call it after `DestroyWindow`; if a
/// caller forgets while the HWND still exists, the shield keeps it until a
/// visibility check confirms it is gone.
pub fn forget(hwnd: isize) {
    let mut s = lock();
    if window_alive(hwnd) {
        s.forget(hwnd);
    } else {
        s.forget_gone(hwnd);
    }
}

/// Restores every Heffy window to ordinary visibility when it drops.
pub struct Grab(());

/// Tells the shield that one of Heffy's own windows appeared, disappeared or
/// was hidden on screen. The next grab then takes a frame composed after
/// this moment (or holds it) instead of an old frame that may still show it.
pub fn note_changed() {
    lock().note_changed_at(Instant::now());
}

/// Starts hiding Heffy's own windows from screen capture for one grab. The
/// moment says when the screen for capture changed (None: nothing visible
/// changed), so the capture backend takes a frame composed after it. The
/// generation is this grab's shield state: any later window-side change
/// while the frame is being taken makes that frame uncertain (HELD).
/// Dropping the guard makes the windows visible to capture again.
pub fn begin_grab() -> (Grab, Option<Instant>, u64) {
    let mut s = lock();
    let hide = s.start_grab();
    let changed_at = s.begin(
        hide,
        visible,
        |s, h| {
            if let Err(e) = apply(h, true, s) {
                eprintln!("heffy: {e}");
            }
        },
        Instant::now,
    );
    let version = s.version();
    (Grab(()), changed_at, version)
}

impl Drop for Grab {
    fn drop(&mut self) {
        let mut s = lock();
        let show = s.end_grab();
        for h in show {
            if let Err(e) = apply(h, false, &mut s) {
                eprintln!("heffy: {e}");
            }
        }
    }
}

/// Why frames are held now, if they are.
#[cfg(windows)]
pub fn held_now() -> Option<&'static str> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{IsWindow, IsWindowVisible};
    lock().held(|h| {
        let hwnd = HWND(h as *mut _);
        // SAFETY: plain reads; a stale handle reads as gone.
        unsafe { IsWindow(Some(hwnd)).as_bool().then(|| IsWindowVisible(hwnd).as_bool()) }
    })
}

#[cfg(not(windows))]
pub fn held_now() -> Option<&'static str> {
    None
}

/// Check both sides of the grab without holding a lock over the backend.
pub struct Guarded {
    inner: Box<dyn Capture>,
    held: Box<dyn FnMut() -> Option<&'static str>>,
}

impl Guarded {
    pub fn new(inner: Box<dyn Capture>, held: Box<dyn FnMut() -> Option<&'static str>>) -> Guarded {
        Guarded { inner, held }
    }
}

impl Capture for Guarded {
    fn refresh(&mut self) {
        self.inner.refresh()
    }
    fn prepare(&mut self, plan: &CapturePlan) {
        self.inner.prepare(plan)
    }
    fn displays(&self) -> Vec<DisplayInfo> {
        self.inner.displays()
    }
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        self.inner.display_bounds(display)
    }
    fn active_display(&self) -> Option<u32> {
        self.inner.active_display()
    }
    fn windows(&self) -> Vec<WindowInfo> {
        self.inner.windows()
    }
    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        let before = lock().menus.snapshot()?;
        // Keep any frame queued before the change, then hide Heffy's windows
        // for this grab only. If a window on screen changed, let the backend
        // take a frame composed after it.
        self.inner.before_affinity_change();
        let (_grab, changed_at, version) = begin_grab();
        if let Some(since) = changed_at {
            self.inner.after_affinity_change(since);
        }
        if let Some(why) = (self.held)() {
            return Err(why.into());
        }
        let frame = self.inner.grab(display, plan)?;
        if let Some(why) = (self.held)() {
            return Err(why.into());
        }
        // A backend that cannot prove the frame was composed after the
        // affinity change withholds it: a stale frame could still show Heffy
        // (S8/S11c). Backends that keep no cached frames default to fresh.
        if !self.inner.frame_fresh() {
            return Err(HELD.into());
        }
        // Any window-side change while the frame was being taken (a window
        // appeared, closed, changed visibility or its affinity failed, or
        // the tray menu opened) makes these pixels uncertain for this grab:
        // hold it now, never wait for the next frame to notice.
        let s = lock();
        let after_menu = s.menus.snapshot()?;
        if after_menu != before {
            return Err("Heffy's tray menu was visible during screen capture.".into());
        }
        if s.version() != version {
            return Err(HELD.into());
        }
        drop(s);
        Ok(frame)
    }
    fn take_note(&mut self) -> Option<String> {
        self.inner.take_note()
    }
    fn pointer(&self) -> Option<[f64; 2]> {
        self.inner.pointer()
    }
    fn frontmost(&self) -> Option<TargetBinding> {
        self.inner.frontmost()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    /// `Guarded` uses the process-wide shield; tests that drive it must not
    /// interleave their window changes.
    static GUARD_LOCK: Mutex<()> = Mutex::new(());

    fn guard_lock() -> std::sync::MutexGuard<'static, ()> {
        GUARD_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Owner bug 4: a window that already has the affinity Windows wants is
    /// not asked again (the toggle used to call SetWindowDisplayAffinity on
    /// every Heffy window, which stopped WebView2 painting). The injected
    /// affinity operation counts its invocations, so the test proves the
    /// REDUNDANT Windows call was avoided, not just that it did not fail.
    #[test]
    fn a_window_already_in_the_wanted_affinity_is_not_asked_again() {
        let mut s = Shield::default();
        let w = 0x7fff_2b3c;
        let calls = Rc::new(Cell::new(0u32));
        // The injected "Windows" side: what it really holds and how often
        // it was asked.
        let state = Rc::new(Cell::new(WDA_NONE_VALUE));
        let reads = {
            let st = state.clone();
            move |_h: isize| Some(st.get())
        };
        let set = {
            let st = state.clone();
            let c = calls.clone();
            move |_h: isize, hide: bool| {
                c.set(c.get() + 1);
                st.set(if hide { WDA_EXCLUDE_VALUE } else { WDA_NONE_VALUE });
                Ok::<(), String>(())
            }
        };
        let mut reads = reads;
        let mut set = set;
        let mut vis = |_h: isize| Some(true);
        // A new window reads as WDA_NONE, so asking for visible is no call.
        assert!(apply_with(w, false, &mut s, &mut reads, &mut set, &mut vis).is_ok());
        assert_eq!(calls.get(), 0, "no affinity call was made");
        assert!(s.open.is_empty() && !s.hidden.contains(&w));
        // Excluding asks the (injected) affinity operation once.
        assert!(apply_with(w, true, &mut s, &mut reads, &mut set, &mut vis).is_ok());
        assert_eq!(calls.get(), 1);
        assert!(s.hidden.contains(&w));
        // Asking again while the window is excluded: no second call.
        assert!(apply_with(w, true, &mut s, &mut reads, &mut set, &mut vis).is_ok());
        assert_eq!(calls.get(), 1, "the redundant call was avoided");
        // Back to visible: one call, and the refusal state is clear.
        assert!(apply_with(w, false, &mut s, &mut reads, &mut set, &mut vis).is_ok());
        assert_eq!(calls.get(), 2);
        assert!(!s.open.contains(&w));
        assert!(!s.hidden.contains(&w));
    }

    /// Review round 2, finding 1: the shield's cache is not proof of what
    /// Windows holds. When the cache says a window is already excluded but
    /// Windows really has it visible, the affinity operation must still be
    /// called; if exclusion then cannot be established, the failure is a
    /// refusal that holds frames (fail closed), never silently assumed
    /// protection. And a real exclusion Windows made while the window shows
    /// is stamped, so the next grab demands a frame from after it (S8/S11c).
    #[test]
    fn a_stale_cache_cannot_skip_the_exclusion_call() {
        let w = 0x7fff_2b3d;
        // The cache says excluded; Windows says visible (WDA_NONE).
        let mut s = Shield::default();
        s.report(w, true, true);
        s.hidden.insert(w);
        let reads = move |_h: isize| Some(WDA_NONE_VALUE);
        let ok_set = |_: isize, _: bool| Ok::<(), String>(());
        let fail_set = |_: isize, _: bool| Err::<(), String>("SetWindowDisplayAffinity: refused".into());
        let vis = |_h: isize| Some(true);
        // Fail closed: the failed exclusion is a refusal, and frames hold
        // while the window shows.
        let mut reads = reads;
        let mut vis = vis;
        let mut fail_set = fail_set;
        let mut ok_set = ok_set;
        assert!(apply_with(w, true, &mut s, &mut reads, &mut fail_set, &mut vis).is_err());
        assert!(s.open.contains(&w), "the failure is a refusal");
        assert_eq!(s.held(|_| Some(true)), Some(HELD));
        // The real call was attempted anyway (the cache was not trusted).
        s.open.clear();
        assert!(apply_with(w, true, &mut s, &mut reads, &mut ok_set, &mut vis).is_ok());
        assert!(s.hidden.contains(&w));
        // The exclusion happened while the window was on screen: the change
        // is stamped, so a grab starting now demands a fresh frame.
        let t = s.changed_at.expect("the exclusion while visible is stamped");
        assert!(t <= Instant::now());
        // Without the stamp there would be no freshness demand.
        assert_eq!(s.begin(vec![], |_| Some(true), |_, _| {}, Instant::now), Some(t));
    }

    /// Review round 3, finding 1: Heffy's WebView hosts are non-layered, so
    /// `GetWindowDisplayAffinity` can refuse the read (Microsoft documents
    /// layered windows as a prerequisite). A refused read alone must not
    /// push the shield into repeating the `WDA_NONE` write: with the cache
    /// agreeing the window is already ordinary, that write is exactly the
    /// redundant affinity operation that stopped the panel painting (owner
    /// bug 4). Exclusion stays fail closed: with a refused read Windows is
    /// still asked for real, and a failed exclusion remains a refusal.
    #[test]
    fn a_refused_read_does_not_repeat_the_ordinary_affinity_write() {
        let mut s = Shield::default();
        let w = 0x7fff_2b3e;
        // The cache says the window is ordinary; the read is refused, the
        // way a non-layered WebView host answers GetWindowDisplayAffinity.
        let reads = move |_h: isize| None::<u32>;
        let calls = Rc::new(Cell::new(0u32));
        let set = {
            let c = calls.clone();
            move |_h: isize, _: bool| {
                c.set(c.get() + 1);
                Ok::<(), String>(())
            }
        };
        let vis = |_h: isize| Some(true);
        let mut reads = reads;
        let mut vis = vis;
        let mut set = set;
        // Restoring the ordinary state: no redundant `WDA_NONE` write, and
        // the window is not turned into a refusal either.
        assert!(apply_with(w, false, &mut s, &mut reads, &mut set, &mut vis).is_ok());
        assert_eq!(calls.get(), 0, "the redundant WDA_NONE write was skipped");
        assert!(s.open.is_empty(), "a skipped write is not a refusal");
        assert!(!s.hidden.contains(&w));

        // Excluding the same window: fail closed, the real write happens
        // even though the read was refused.
        assert!(apply_with(w, true, &mut s, &mut reads, &mut set, &mut vis).is_ok());
        assert_eq!(calls.get(), 1, "exclusion is asked for real");
        assert!(s.hidden.contains(&w));

        // And a failed exclusion with a refused read is still a refusal.
        let mut fail_set = |_: isize, _: bool| Err::<(), String>("SetWindowDisplayAffinity: refused".into());
        assert!(apply_with(w, true, &mut s, &mut reads, &mut fail_set, &mut vis).is_err());
        assert!(s.open.contains(&w), "the failed exclusion holds frames");
        assert_eq!(s.held(|_| Some(true)), Some(HELD));
    }

    /// Review round 3, finding 5: when the real affinity call fails, the
    /// error Windows answered is kept, so an affinity failure can be
    /// diagnosed from the message instead of a generic string.
    #[test]
    fn a_failed_affinity_write_keeps_the_real_windows_error() {
        let mut s = Shield::default();
        let w = 0x7fff_2b3f;
        let detail = "SetWindowDisplayAffinity: The handle is invalid (0x80070006)";
        let reads = move |_h: isize| None::<u32>;
        let fail_set = move |_: isize, _: bool| Err::<(), String>(detail.into());
        let vis = |_h: isize| Some(true);
        let mut reads = reads;
        let mut vis = vis;
        let mut fail_set = fail_set;
        let err = apply_with(w, true, &mut s, &mut reads, &mut fail_set, &mut vis).unwrap_err();
        assert_eq!(err, detail, "the real Windows error is not replaced");
        assert!(s.open.contains(&w), "the failure is still a refusal");
    }

    /// Review round 2, finding 1: an apply whose stale cache is fixed up
    /// inside a grab stamps the change itself; `begin` must return that
    /// stamp for THIS grab, not leave it for the next one (a frame composed
    /// before the fix-up could still show the window).
    #[test]
    fn a_cache_fixup_during_a_grab_demands_a_fresh_frame_now() {
        let mut s = Shield::default();
        s.track(7, false);
        s.hidden.insert(7);
        s.report(7, true, true);
        let t = Instant::now();
        // The apply closure stands in for an apply_with that found the
        // cache wrong and stamped the real change itself.
        let stamping = |s: &mut Shield, _h: isize| {
            s.report(7, true, true);
            s.note_changed_at(t);
        };
        assert_eq!(
            s.begin(vec![7], |_| Some(true), stamping, || t),
            Some(t),
            "the grab itself carries the fix-up's freshness demand"
        );
    }

    /// Review, owner bug 4: the toggle updates every Heffy window's
    /// permission and affinity in one transaction, so a grab that starts
    /// during the change sees the finished policy, not a half-updated mix.
    /// A fake `apply` stands in for Windows (it does the same bookkeeping);
    /// the handles are not real windows, so `visible` reads as gone and the
    /// change stamp only counts once real windows are checked live.
    #[cfg(windows)]
    #[test]
    fn the_toggle_updates_every_window_in_one_transaction() {
        let mut s = Shield::default();
        let fake = |h: isize, hide: bool, s: &mut Shield| {
            s.report(h, hide, true);
            if hide {
                s.hidden.insert(h);
            } else {
                s.hidden.remove(&h);
            }
            Ok(())
        };
        s.track(7, false);
        s.track(8, false);
        // One call flips every window's permission (and asks Windows for
        // the affinity of each) before any caller can see the new state.
        let changed = s.set_all(&[7, 8], true, fake);
        assert!(changed.is_empty(), "outside a grab nothing was hidden");
        assert!(s.windows[&7]);
        assert!(s.windows[&8]);
        // A grab starting right after hides nothing: the finished policy
        // already lets the model see both windows.
        assert!(s.start_grab().is_empty());
        s.end_grab();

        // Hidden again while a grab runs: both windows change in the same
        // transaction and are out of capture at once.
        s.start_grab();
        let changed = s.set_all(&[7, 8], false, fake);
        assert_eq!(changed, vec![7, 8]);
        assert!(!s.windows[&7]);
        assert!(!s.windows[&8]);
        assert!(s.hidden.contains(&7) && s.hidden.contains(&8));
        assert!(s.start_grab().is_empty(), "a nested grab adds nothing: they are hidden");
        s.end_grab();

        // The grab ended but the test never asked Windows to restore: one
        // transaction puts both windows back at once.
        let changed = s.set_all(&[7, 8], true, fake);
        assert_eq!(changed, vec![7, 8]);
        assert!(s.hidden.is_empty());
    }

    #[test]
    fn a_refused_window_holds_frames_while_it_shows() {
        let mut s = Shield::default();
        s.report(7, true, true);
        assert_eq!(s.held(|_| Some(true)), None, "hidden from capture as asked");
        s.report(7, true, false);
        assert_eq!(s.held(|_| Some(true)), Some(HELD));
        assert_eq!(s.held(|_| Some(false)), None, "not on screen: nothing to see");
        assert_eq!(s.held(|_| Some(true)), Some(HELD), "shown again: held again");
        // The user lets the model see Heffy: nothing to hide.
        s.report(7, false, true);
        assert_eq!(s.held(|_| Some(true)), None);
        // A refused window that is gone no longer counts.
        s.report(8, true, false);
        assert_eq!(s.held(|_| None), None);
        assert_eq!(s.held(|_| Some(true)), None);
        // A later success clears the refusal.
        s.report(9, true, false);
        s.report(9, true, true);
        assert_eq!(s.held(|_| Some(true)), None);
    }

    #[test]
    fn a_menu_that_opens_and_closes_during_capture_discards_only_that_frame() {
        let mut menus = Menus::default();
        let before = menus.snapshot().unwrap();
        menus.begin();
        assert!(menus.snapshot().is_err());
        menus.open -= 1;
        let after = menus.snapshot().unwrap();
        assert_ne!(before, after);
        assert_eq!(menus.snapshot().unwrap(), after);
    }

    #[test]
    fn a_frame_must_still_be_safe_when_the_grab_finishes() {
        let _guard = guard_lock();
        let (b, _) = heffy_client_core::fakes::backends(None);
        let mut checks = [None, Some(HELD), None, None].into_iter();
        let mut g = Guarded::new(b.capture, Box::new(move || checks.next().unwrap()));
        let d = g.displays()[0].id;
        let plan = CapturePlan {
            region: g.display_bounds(d).unwrap(),
            keep: None,
            windows: None,
        };
        assert_eq!(g.grab(d, &plan).unwrap_err(), HELD);
        assert!(g.grab(d, &plan).is_ok());
    }

    #[test]
    fn the_guard_refuses_the_grab_with_the_reason() {
        let _guard = guard_lock();
        let (b, _h) = heffy_client_core::fakes::backends(None);
        let on = Rc::new(Cell::new(false));
        let o = on.clone();
        let mut g = Guarded::new(b.capture, Box::new(move || o.get().then_some(HELD)));
        let d = g.displays()[0].id;
        let bounds = g.display_bounds(d).unwrap();
        let plan = CapturePlan {
            region: bounds,
            keep: None,
            windows: None,
        };
        assert!(g.grab(d, &plan).is_ok());
        on.set(true);
        assert_eq!(g.grab(d, &plan).unwrap_err(), HELD);
        on.set(false);
        assert!(g.grab(d, &plan).is_ok());
    }
    #[test]
    fn windows_are_hidden_only_while_a_grab_runs_and_never_when_the_model_may_see_them() {
        let mut s = Shield::default();
        assert!(!s.track(7, false), "outside a grab the window is visible to capture");
        assert!(!s.track(8, true), "the model may see this one even during a grab");
        assert_eq!(
            s.start_grab(),
            vec![7],
            "only the window the model may not see is hidden"
        );
        s.report(7, true, true);
        assert_eq!(s.held(|_| Some(true)), None);
        assert_eq!(s.end_grab().len(), 2, "every window is visible to capture again");
        assert_eq!(s.held(|_| Some(true)), None, "a refusal only counts during the grab");
        // A refused hide holds frames while the grab runs (S8/S11c).
        s.start_grab();
        s.report(7, true, false);
        assert_eq!(s.held(|_| Some(true)), Some(HELD));
        assert_eq!(s.held(|_| Some(false)), None, "not on screen: nothing to see");
        s.end_grab();
        assert_eq!(s.held(|_| Some(true)), None);
        // A destroyed window is forgotten: only the window the model may see
        // is left, so nothing needs hiding.
        s.forget_gone(7);
        assert!(s.start_grab().is_empty(), "no stale handle left over");
        s.end_grab();
    }

    #[test]
    fn a_grab_with_no_visible_window_to_hide_keeps_the_cached_frame() {
        let mut s = Shield::default();
        s.track(7, false);
        let first = s.start_grab();
        assert_eq!(first, vec![7]);
        s.end_grab();
        // Even if a window handle is gone, the grab still starts and ends.
        s.track(99, true);
        assert!(s.start_grab().contains(&7));
        s.end_grab();
    }

    /// S8/S11c: a Heffy window that went from visible on screen to hidden
    /// between two grabs changes the picture even when its display affinity
    /// is applied while it is hidden (the old `changed=false` path). The grab
    /// must demand a frame composed after that change.
    #[test]
    fn a_window_hidden_between_grabs_changes_the_grab_even_without_affinity_change() {
        let mut s = Shield::default();
        s.track(7, false);
        let t1 = Instant::now();
        // First grab: the window is visible, so hiding it changes capture.
        assert_eq!(
            s.begin(vec![7], |_| Some(true), |s, h| s.report(h, true, true), || t1),
            Some(t1)
        );
        // The grab ends and Windows restores ordinary affinity.
        s.report(7, false, true);
        s.hidden.remove(&7);
        s.end_grab();
        // Between grabs the window is hidden. Applying affinity to a hidden
        // window changes nothing visible, but a cached frame may still show it.
        let t2 = t1 + Duration::from_secs(1);
        assert_eq!(
            s.begin(vec![7], |_| Some(false), |s, h| s.report(h, true, true), || t2),
            Some(t2),
            "visible -> hidden between grabs must demand a fresh frame"
        );
    }

    /// S8/S11c: when the app knows the exact moment a window was hidden, the
    /// grab uses that moment, so the frame the compositor made after the hide
    /// is accepted instead of being held until the next screen change.
    #[test]
    fn a_hide_note_marks_the_grab_with_the_exact_hide_time() {
        let mut s = Shield::default();
        s.track(7, false);
        let t1 = Instant::now();
        assert_eq!(
            s.begin(vec![7], |_| Some(true), |s, h| s.report(h, true, true), || t1),
            Some(t1)
        );
        s.report(7, false, true);
        s.hidden.remove(&7);
        s.end_grab();
        let t_hide = t1 + Duration::from_millis(200);
        s.note_changed_at(t_hide);
        let t_grab = t_hide + Duration::from_millis(100);
        assert_eq!(
            s.begin(vec![7], |_| Some(false), |s, h| s.report(h, true, true), || t_grab),
            Some(t_hide),
            "the hide moment, not the later grab, is the freshness baseline"
        );
        assert_eq!(
            s.begin(Vec::new(), |_| Some(false), |_, _| {}, || t_grab),
            None,
            "the note is consumed by one grab"
        );
    }

    /// Nothing changed on screen: no freshness requirement, so a cached frame
    /// of an unchanged screen still flows.
    #[test]
    fn a_grab_with_no_visible_change_demands_no_new_frame() {
        let t = Instant::now();
        let mut s = Shield::default();
        s.track(7, false);
        assert_eq!(
            s.begin(vec![7], |_| Some(false), |s, h| s.report(h, true, true), || t),
            None
        );
    }

    /// S8/S11c through the guard: a frame the backend cannot prove was made
    /// after the change is withheld as HELD, never sent to the model.
    #[test]
    fn the_guard_holds_a_frame_the_backend_cannot_prove_fresh() {
        let _guard = guard_lock();
        struct Stale(Box<dyn Capture>, Rc<Cell<bool>>);
        impl Capture for Stale {
            fn displays(&self) -> Vec<DisplayInfo> {
                self.0.displays()
            }
            fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
                self.0.display_bounds(display)
            }
            fn windows(&self) -> Vec<WindowInfo> {
                self.0.windows()
            }
            fn frame_fresh(&self) -> bool {
                self.1.get()
            }
            fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
                self.0.grab(display, plan)
            }
        }
        let (b, _h) = heffy_client_core::fakes::backends(None);
        let fresh = Rc::new(Cell::new(false));
        let mut g = Guarded::new(Box::new(Stale(b.capture, fresh.clone())), Box::new(|| None));
        let d = g.displays()[0].id;
        let plan = CapturePlan {
            region: g.display_bounds(d).unwrap(),
            keep: None,
            windows: None,
        };
        assert_eq!(g.grab(d, &plan).unwrap_err(), HELD);
        fresh.set(true);
        assert!(g.grab(d, &plan).is_ok());
    }

    /// N5 through the guard: the backend's note on the last grab (which
    /// windows the password scan blacked out) reaches the session's log.
    #[test]
    fn the_guard_passes_the_backend_note_on() {
        let _guard = guard_lock();
        struct Noting(Box<dyn Capture>, Option<String>);
        impl Capture for Noting {
            fn displays(&self) -> Vec<DisplayInfo> {
                self.0.displays()
            }
            fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
                self.0.display_bounds(display)
            }
            fn windows(&self) -> Vec<WindowInfo> {
                self.0.windows()
            }
            fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
                self.0.grab(display, plan)
            }
            fn take_note(&mut self) -> Option<String> {
                self.1.take()
            }
        }
        let (b, _h) = heffy_client_core::fakes::backends(None);
        let noted = Noting(b.capture, Some("password scan: blacked out: Chrome_WidgetWin_1".into()));
        let mut g = Guarded::new(Box::new(noted), Box::new(|| None));
        assert_eq!(
            g.take_note().as_deref(),
            Some("password scan: blacked out: Chrome_WidgetWin_1")
        );
        assert_eq!(g.take_note(), None);
    }

    /// S8/S11c: a refusal recorded for a closing window must not vanish in
    /// `forget` while a grab is still running: the HWND can still be visible
    /// until `DestroyWindow` returns, so the current grab must keep holding.
    #[test]
    fn a_refusal_is_kept_after_forget_until_the_grab_ends() {
        let mut s = Shield::default();
        s.track(7, false);
        s.start_grab();
        s.report(7, true, false);
        assert_eq!(s.held(|_| Some(true)), Some(HELD));
        s.forget(7);
        assert_eq!(
            s.held(|_| Some(true)),
            Some(HELD),
            "forgetting a closing window keeps its refusal during the grab"
        );
        // Once the HWND is really gone the refusal may be dropped; the grab
        // generation still holds the frame that spanned the change.
        assert_eq!(s.held(|_| None), None);
        s.end_grab();
        assert!(s.open.is_empty(), "the end of the grab clears it");
        // Outside a grab a destroyed window's refusal is forgotten at once.
        let mut s = Shield::default();
        s.report(8, true, false);
        s.forget(8);
        assert_eq!(s.held(|_| Some(true)), None);
    }

    /// S8/S11c: closing a window starts before `DestroyWindow` returns.
    /// Even if `forget` was called before the window disappeared, the next
    /// grab must still treat the HWND as tracked: a grab starting while the
    /// window is still closing must try to hide it and hold a refusal, not
    /// hand the model a frame with it on screen.
    #[test]
    fn a_window_still_closing_when_a_grab_starts_is_still_hidden() {
        let mut s = Shield::default();
        s.track(7, false);
        // Closing began and `forget` was called while the HWND still exists.
        s.forget(7);
        let hide = s.start_grab();
        assert_eq!(hide, vec![7], "a grab during the close still sees the HWND");
        let t = Instant::now();
        assert_eq!(
            s.begin(hide, |_| Some(true), |s, h| s.report(h, true, false), || t),
            Some(t),
            "the still visible closing window changes capture"
        );
        assert_eq!(
            s.held(|_| Some(true)),
            Some(HELD),
            "the refusal holds the frame taken while the window closes"
        );
        // DestroyWindow has now returned and a visibility check confirms it
        // is gone; neither the handle nor its refusal may linger.
        assert_eq!(s.held(|_| None), None);
        s.end_grab();
        assert!(s.start_grab().is_empty(), "confirmed gone leaves no handle");
        s.end_grab();
    }

    /// S8/S11c: a window that closes during a grab keeps its handle and
    /// refusal until the visibility check confirms it gone, so the frame
    /// spanning the close is held, and the next clean grab flows.
    #[test]
    fn a_window_closing_during_a_grab_keeps_its_refusal_until_confirmed_gone() {
        let mut s = Shield::default();
        s.track(7, false);
        let hide = s.start_grab();
        let t = Instant::now();
        assert_eq!(
            s.begin(hide, |_| Some(true), |s, h| s.report(h, true, false), || t),
            Some(t)
        );
        s.forget(7);
        assert_eq!(
            s.held(|_| Some(true)),
            Some(HELD),
            "the refusal stays while DestroyWindow may not have returned yet"
        );
        assert_eq!(s.held(|_| None), None, "gone: nothing left to hold");
        s.end_grab();
        assert!(s.open.is_empty(), "the end of the grab clears the refusal");
        assert!(s.start_grab().is_empty(), "the confirmed gone handle is gone");
        s.end_grab();
    }

    /// S8/S11c: when `DestroyWindow` fails, the HWND stays alive. If it is
    /// merely hidden at the next grab (`Some(false)`, not `None`), it must
    /// remain tracked and keep its refusal; it can come back on screen and
    /// must be hidden again.
    #[test]
    fn a_live_hidden_window_survives_a_failed_destroy() {
        let mut s = Shield::default();
        s.track(7, false);
        // DestroyWindow failed: forget sees a live HWND and marks it closing.
        s.forget(7);
        let hide = s.start_grab();
        assert_eq!(hide, vec![7], "the live HWND is still tracked");
        let t = Instant::now();
        assert_eq!(
            s.begin(hide, |_| Some(false), |s, h| s.report(h, true, false), || t),
            None,
            "a hidden window changes nothing visible yet"
        );
        assert!(s.closing.contains(&7), "a live hidden window is not confirmed gone");
        assert!(s.windows.contains_key(&7), "and stays tracked");
        assert!(s.open.contains(&7), "its WDA refusal is kept while it lives");
        assert_eq!(s.held(|_| Some(false)), None, "hidden: not shown now");
        s.end_grab();
        // It was hidden, not gone. When it shows again, the next grab must
        // still try to hide it and hold a refusal.
        let hide = s.start_grab();
        assert_eq!(hide, vec![7], "a live hidden window must not be dropped");
        let t = Instant::now();
        assert_eq!(
            s.begin(hide, |_| Some(true), |s, h| s.report(h, true, false), || t),
            Some(t),
            "the returning window changes capture"
        );
        assert_eq!(s.held(|_| Some(true)), Some(HELD));
        s.end_grab();
        // Only a confirmed gone HWND (`None`) is removed.
        assert_eq!(s.held(|_| None), None);
        assert!(s.start_grab().is_empty(), "a confirmed gone HWND leaves no handle");
        s.end_grab();
    }

    /// Every window-side mutation (track, affinity report, forget, note)
    /// bumps the shield generation used to reject a frame taken across it.
    #[test]
    fn every_window_change_bumps_the_shield_generation() {
        let mut s = Shield::default();
        let mut v = s.version();
        s.track(7, false);
        assert_ne!(s.version(), v);
        v = s.version();
        s.report(7, true, false);
        assert_ne!(s.version(), v);
        v = s.version();
        s.note_changed_at(Instant::now());
        assert_ne!(s.version(), v);
        s.report(11, true, false);
        // Reading the refusal (held) is not itself a window change.
        v = s.version();
        assert_eq!(s.held(|_| Some(true)), Some(HELD));
        assert_eq!(s.version(), v);
        v = s.version();
        s.forget(7);
        assert_ne!(s.version(), v);
    }

    /// A wrapper that runs `action` after the inner backend took the frame,
    /// the worst moment for a window change: both visibility checks around
    /// the grab may miss it, so the guard must notice the shield generation.
    struct Mutating(Box<dyn Capture>, Box<dyn FnMut()>);
    impl Capture for Mutating {
        fn displays(&self) -> Vec<DisplayInfo> {
            self.0.displays()
        }
        fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
            self.0.display_bounds(display)
        }
        fn windows(&self) -> Vec<WindowInfo> {
            self.0.windows()
        }
        fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
            let frame = self.0.grab(display, plan);
            (self.1)();
            frame
        }
    }

    fn plan_for(g: &Guarded) -> (u32, CapturePlan) {
        let d = g.displays()[0].id;
        let plan = CapturePlan {
            region: g.display_bounds(d).unwrap(),
            keep: None,
            windows: None,
        };
        (d, plan)
    }

    /// S8/S11c: a window shown, hidden or closed (note_changed) while the
    /// frame is being taken holds that frame as HELD; the next clean grab
    /// flows again.
    #[test]
    fn a_window_note_during_a_grab_holds_only_that_frame() {
        let _guard = guard_lock();
        let done = Rc::new(Cell::new(false));
        let d = done.clone();
        let action = move || {
            if !d.replace(true) {
                note_changed();
            }
        };
        let (b, _h) = heffy_client_core::fakes::backends(None);
        let mut g = Guarded::new(Box::new(Mutating(b.capture, Box::new(action))), Box::new(|| None));
        let (d, plan) = plan_for(&g);
        assert_eq!(g.grab(d, &plan).unwrap_err(), HELD);
        assert!(g.grab(d, &plan).is_ok(), "the next grab has no mid-grab change");
    }

    /// S8/S11c: forgetting/closing a window inside a grab holds that frame
    /// even when both visibility checks see nothing refusable.
    #[test]
    fn a_window_closed_during_a_grab_holds_that_frame() {
        let _guard = guard_lock();
        let done = Rc::new(Cell::new(false));
        let d = done.clone();
        let action = move || {
            if !d.replace(true) {
                forget(9_999);
            }
        };
        let (b, _h) = heffy_client_core::fakes::backends(None);
        let mut g = Guarded::new(Box::new(Mutating(b.capture, Box::new(action))), Box::new(|| None));
        let (d, plan) = plan_for(&g);
        assert_eq!(g.grab(d, &plan).unwrap_err(), HELD);
        assert!(g.grab(d, &plan).is_ok());
    }

    /// S8/S11c: the exact close sequence of the panel/overlay — destroy the
    /// window, note the screen change, then forget the HWND — landing while
    /// the frame is being taken must still hold that frame, not just a
    /// plain forget with no screen change.
    #[test]
    fn a_window_destroyed_and_noted_during_a_grab_holds_that_frame() {
        let _guard = guard_lock();
        let done = Rc::new(Cell::new(false));
        let d = done.clone();
        let action = move || {
            if !d.replace(true) {
                note_changed();
                forget(0x4321);
            }
        };
        let (b, _h) = heffy_client_core::fakes::backends(None);
        let mut g = Guarded::new(Box::new(Mutating(b.capture, Box::new(action))), Box::new(|| None));
        let (d, plan) = plan_for(&g);
        assert_eq!(g.grab(d, &plan).unwrap_err(), HELD);
        assert!(g.grab(d, &plan).is_ok(), "the next grab is clean again");
    }

    /// S8/S11c: a window whose exclusion Windows refuses (WDA fails) that
    /// appears and closes entirely inside one grab. Both visibility checks
    /// miss it (`held` always answers None here); the shield generation and
    /// the kept refusal must still hold that frame.
    #[cfg(windows)]
    #[test]
    fn a_refused_window_that_appears_and_closes_inside_a_grab_holds_that_frame() {
        let _guard = guard_lock();
        let done = Rc::new(Cell::new(false));
        let d = done.clone();
        let action = move || {
            if !d.replace(true) {
                use windows::Win32::Foundation::HWND;
                let hwnd = HWND(0x1234 as *mut _);
                // During a grab `see=false` asks to exclude it; the bogus
                // handle makes SetWindowDisplayAffinity fail (WDA refusal).
                let _ = set_affinity(hwnd, false);
                forget(hwnd.0 as isize);
            }
        };
        let (b, _h) = heffy_client_core::fakes::backends(None);
        let mut g = Guarded::new(Box::new(Mutating(b.capture, Box::new(action))), Box::new(|| None));
        let (d, plan) = plan_for(&g);
        assert_eq!(g.grab(d, &plan).unwrap_err(), HELD);
        assert!(g.grab(d, &plan).is_ok());
    }
}
