//! UI Automation on the bound target only: ElementFromHandleBuildCache on each
//! of the target's top-level windows with one cache request (control view,
//! subtree), then `uia::to_ax`. Field values are read afterwards for plain
//! text fields only; a password field, and anything under one, is never read.
//!
//! A Store app is read from its CoreWindow (winlist::owner), never from the
//! frame host that draws every Store app. The web views in an app's window
//! are read directly ([`WinAx::around_web_views`]). The session waits for a
//! read, so a window that does not answer in time is left out.
//!
//! Acting never touches the pointer: InvokePattern, TogglePattern,
//! SelectionItemPattern, ExpandCollapsePattern, ValuePattern.SetValue and
//! SetFocus on the element the session picked from the table, and as the last
//! press choice LegacyIAccessible DoDefaultAction (classic Win32 controls with
//! none of those patterns). One action is chosen in `uia::plan_act`; never a
//! password field.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use heffy_client_core::backend::{Accessibility, AxAction, Focused};
use heffy_client_core::privacy::{AxNode, TargetBinding};
use heffy_client_core::protocol::AxElement;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationCondition,
    IUIAutomationElement, IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
    IUIAutomationLegacyIAccessiblePattern, IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern,
    IUIAutomationValuePattern, TreeScope_Children, TreeScope_Descendants, TreeScope_Subtree,
    UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId,
    UIA_ExpandCollapsePatternId, UIA_HelpTextPropertyId, UIA_InvokePatternId, UIA_IsControlElementPropertyId,
    UIA_IsDialogPropertyId, UIA_IsEnabledPropertyId, UIA_IsPasswordPropertyId, UIA_LegacyIAccessiblePatternId,
    UIA_NamePropertyId, UIA_NativeWindowHandlePropertyId, UIA_PROPERTY_ID, UIA_ProcessIdPropertyId,
    UIA_SelectionItemPatternId, UIA_TextControlTypeId, UIA_TogglePatternId, UIA_ValuePatternId,
    UIA_WindowIsModalPropertyId,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, WindowFromPoint};
use windows::core::BSTR;
use windows::core::Interface;

use super::probe;
use crate::uia::{self, FocusAncestor, Patterns, UiaAct, UiaElement, property};
use crate::winlist;

// The pure module's ids are the SDK's: checked when this compiles for Windows.
const _: () = {
    assert!(UIA_BoundingRectanglePropertyId.0 == property::BOUNDING_RECTANGLE);
    assert!(UIA_ProcessIdPropertyId.0 == property::PROCESS_ID);
    assert!(UIA_ControlTypePropertyId.0 == property::CONTROL_TYPE);
    assert!(UIA_NamePropertyId.0 == property::NAME);
    assert!(UIA_IsEnabledPropertyId.0 == property::IS_ENABLED);
    assert!(UIA_AutomationIdPropertyId.0 == property::AUTOMATION_ID);
    assert!(UIA_HelpTextPropertyId.0 == property::HELP_TEXT);
    assert!(UIA_IsPasswordPropertyId.0 == property::IS_PASSWORD);
    assert!(UIA_ClassNamePropertyId.0 == property::CLASS_NAME);
    assert!(UIA_WindowIsModalPropertyId.0 == property::WINDOW_IS_MODAL);
    assert!(UIA_IsDialogPropertyId.0 == property::IS_DIALOG);
};

/// Bounds of one read, so a huge app cannot stall the session.
const MAX_NODES: usize = 3000;
const MAX_DEPTH: usize = 40;
/// One window answers within this, or it is left out. Windows would wait 20 s,
/// and meanwhile the session neither listens nor sees; the brain itself waits
/// 2 s for an answer.
const READ_TIMEOUT_MS: u32 = 1500;
/// An action may open something that answers late: Windows' own default.
const ACT_TIMEOUT_MS: u32 = 20_000;
/// A window that did not answer in time is not asked again for this long, and
/// for twice as long after every next time: an app that was only starting is
/// soon back, and one that hangs does not cost a wait at every step.
const LEFT_ALONE: Duration = Duration::from_secs(2);
const LEFT_ALONE_MOST: Duration = Duration::from_secs(30);
/// After this long the app's windows further down are left out.
const ALL_WINDOWS: Duration = Duration::from_secs(3);
/// An app's own frame around a web view is walked in at most this many steps
/// ([`WinAx::around_web_views`]); a larger one is read in one go like any
/// other window.
const MAX_STEPS: usize = 200;

/// Why such a frame was not walked to its end.
enum Stop {
    /// It has too many elements for that, or takes too long.
    Large,
    /// An element or a page in it did not answer, or is gone.
    Silent,
}

fn err(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |e| format!("uia: {what}: {e}")
}

/// A cached boolean property; false when it is not cached, not supported or
/// not a boolean.
unsafe fn cached_bool(e: &IUIAutomationElement, id: i32) -> bool {
    // SAFETY: a cached read on an element from this thread's UIA client.
    unsafe { e.GetCachedPropertyValue(UIA_PROPERTY_ID(id)) }
        .ok()
        .and_then(|v| bool::try_from(&v).ok())
        .unwrap_or(false)
}

pub struct WinAx {
    /// Background mode (#747): focus-stealing UIA actions are refused.
    background: bool,
    uia: IUIAutomation2,
    cache: IUIAutomationCacheRequest,
    /// One element of an app's own frame around a web view: the same, and the
    /// window it is.
    step: IUIAutomationCacheRequest,
    any: IUIAutomationCondition,
    /// When the read in hand began.
    started: Instant,
    /// The windows that did not answer in time: until when each is left alone,
    /// and how long that is.
    silent: HashMap<isize, (Instant, Duration)>,
    /// The windows around a web view whose frame is too large to be walked.
    large: HashSet<isize>,
    /// Live elements of the last read, indexed by `UiaElement::handle`.
    store: Vec<IUIAutomationElement>,
    last: Vec<UiaElement>,
    /// A second client for focus reads, with short timeouts: a hung app
    /// must not stall the session's `client.state`.
    quick: Option<IUIAutomation>,
}

impl WinAx {
    pub fn new(background: bool) -> Result<WinAx, String> {
        let _one = super::making_a_client();
        // SAFETY: COM is initialized (MTA) by win::init.
        unsafe {
            let uia: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).map_err(err("CUIAutomation"))?;
            uia.SetConnectionTimeout(READ_TIMEOUT_MS).map_err(err("timeout"))?;
            let request = || -> Result<IUIAutomationCacheRequest, String> {
                let cache = uia.CreateCacheRequest().map_err(err("cache request"))?;
                for id in property::CACHED {
                    cache.AddProperty(UIA_PROPERTY_ID(id)).map_err(err("cache property"))?;
                }
                for id in property::DIALOG {
                    // An older system refuses IsDialog: the others still tell a dialog.
                    let _ = cache.AddProperty(UIA_PROPERTY_ID(id));
                }
                Ok(cache)
            };
            let step = request()?;
            for id in [UIA_NativeWindowHandlePropertyId, UIA_IsControlElementPropertyId] {
                step.AddProperty(id).map_err(err("cache property"))?;
            }
            let any = uia.CreateTrueCondition().map_err(err("condition"))?;
            let cache = request()?;
            cache.SetTreeScope(TreeScope_Subtree).map_err(err("tree scope"))?;
            cache
                .SetTreeFilter(&uia.ControlViewCondition().map_err(err("control view"))?)
                .map_err(err("tree filter"))?;
            Ok(WinAx {
                background,
                uia,
                cache,
                step,
                any,
                started: Instant::now(),
                silent: HashMap::new(),
                large: HashSet::new(),
                store: Vec::new(),
                last: Vec::new(),
                quick: quick_client(),
            })
        }
    }

    /// The elements of one window of the app `pid`. None: it closed, or it did
    /// not answer in time and is left alone for a while.
    fn window(&mut self, raw: isize, pid: u32) -> Option<UiaElement> {
        let now = Instant::now();
        self.started = now;
        self.silent.retain(|_, (until, _)| *until + LEFT_ALONE_MOST > now);
        let before = self.silent.get(&raw).copied();
        if before.is_some_and(|(until, _)| until > now) {
            return None;
        }
        // SAFETY: a plain setter on this thread's client.
        let _ = unsafe { self.uia.SetTransactionTimeout(READ_TIMEOUT_MS) };
        let found = self.ask(raw, pid);
        if found.is_none() && self.late(READ_TIMEOUT_MS) {
            let pause = before.map_or(LEFT_ALONE, |(_, last)| (2 * last).min(LEFT_ALONE_MOST));
            self.silent.insert(raw, (Instant::now() + pause, pause));
        } else {
            self.silent.remove(&raw);
        }
        found
    }

    /// The window, with every web view in it asked directly.
    fn ask(&mut self, raw: isize, pid: u32) -> Option<UiaElement> {
        let h = probe::hwnd(raw);
        let web = probe::hosts_web_view(h);
        let found = if !web || self.large.contains(&raw) {
            self.whole(h, false)
        } else {
            match self.around_web_views(h) {
                Err(Stop::Large) => {
                    self.large.insert(raw);
                    self.whole(h, false)
                }
                walked => walked.ok(),
            }
        };
        let Some(mut found) = found else {
            self.large.remove(&raw);
            return None;
        };
        if web {
            owned_by(&mut found, pid, &mut HashMap::new());
        }
        Some(found)
    }

    /// The read in hand has taken this long already.
    fn late(&self, ms: u32) -> bool {
        self.started.elapsed() >= Duration::from_millis(ms.into())
    }

    /// One window read in one go, everything cached.
    fn whole(&mut self, h: HWND, under_password: bool) -> Option<UiaElement> {
        // SAFETY: a UIA client call on this thread's client.
        let root = unsafe { self.uia.ElementFromHandleBuildCache(h, &self.cache) }.ok()?;
        Some(self.read(&root, under_password, 0))
    }

    /// An app's own window with web views in it (WhatsApp, Teams). Read in one
    /// go, every element of the page goes through the app's process one by
    /// one: WhatsApp took 19 s and then failed. So the app's own frame, a few
    /// buttons, is read step by step without entering the pages, and every
    /// page is asked directly.
    fn around_web_views(&mut self, h: HWND) -> Result<UiaElement, Stop> {
        // SAFETY: a UIA client call on this thread's client.
        let root = unsafe { self.uia.ElementFromHandleBuildCache(h, &self.step) }.map_err(|_| Stop::Silent)?;
        self.frame(&root, false, &mut Vec::new(), &mut 0)
    }

    /// One element of that frame with everything under it.
    fn frame(
        &mut self,
        e: &IUIAutomationElement,
        under_password: bool,
        pages: &mut Vec<HWND>,
        steps: &mut usize,
    ) -> Result<UiaElement, Stop> {
        *steps += 1;
        if *steps > MAX_STEPS || self.late(READ_TIMEOUT_MS) {
            return Err(Stop::Large);
        }
        let mut out = self.element(e, under_password);
        let under_password = under_password || out.is_password;
        // SAFETY: UIA client calls on this thread's client.
        unsafe {
            if !cached_bool(e, UIA_IsControlElementPropertyId.0) {
                // Layout only, as the control view leaves it out: just the way to its children.
                (out.control_type, out.name) = (0, String::new());
            }
            let silent = |_| Stop::Silent;
            let found = e
                .FindAllBuildCache(TreeScope_Children, &self.any, &self.step)
                .map_err(silent)?;
            for i in 0..found.Length().map_err(silent)? {
                let child = found.GetElement(i).map_err(silent)?;
                let own = child.CachedNativeWindowHandle().unwrap_or_default();
                if own.0.is_null() || !probe::is_chromium(own) {
                    out.children.push(self.frame(&child, under_password, pages, steps)?);
                } else if !pages.contains(&own) {
                    pages.push(own);
                    out.children.push(self.whole(own, under_password).ok_or(Stop::Silent)?);
                }
            }
        }
        Ok(out)
    }

    /// One cached element to the pure struct, with everything under it.
    fn read(&mut self, e: &IUIAutomationElement, under_password: bool, depth: usize) -> UiaElement {
        let mut out = self.element(e, under_password);
        // SAFETY: cached reads on an element from this thread's UIA client.
        unsafe {
            if depth < MAX_DEPTH
                && self.store.len() < MAX_NODES
                && let Ok(children) = e.GetCachedChildren()
            {
                let n = children.Length().unwrap_or(0);
                for i in 0..n {
                    if self.store.len() >= MAX_NODES {
                        break;
                    }
                    if let Ok(c) = children.GetElement(i) {
                        let child = self.read(&c, under_password || out.is_password, depth + 1);
                        out.children.push(child);
                    }
                }
            }
        }
        out
    }

    /// One cached element without its children; its value read only when allowed.
    fn element(&mut self, e: &IUIAutomationElement, under_password: bool) -> UiaElement {
        // SAFETY: cached reads on an element from this thread's UIA client.
        unsafe {
            let control_type = e.CachedControlType().map(|c| c.0).unwrap_or(0); // unknown: "group", never listed as a control
            let is_password = e.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(true); // unknown: treat as secret
            let r = e.CachedBoundingRectangle().unwrap_or_default();
            let mut out = UiaElement {
                handle: self.store.len(),
                control_type,
                name: e.CachedName().map(|s| s.to_string()).unwrap_or_default(),
                automation_id: e.CachedAutomationId().map(|s| s.to_string()).unwrap_or_default(),
                help_text: e.CachedHelpText().map(|s| s.to_string()).unwrap_or_default(),
                is_enabled: e.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(false),
                is_password,
                process_id: e.CachedProcessId().unwrap_or(0) as u32,
                class_name: e.CachedClassName().map(|s| s.to_string()).unwrap_or_default(),
                is_dialog: cached_bool(e, property::IS_DIALOG),
                is_modal: cached_bool(e, property::WINDOW_IS_MODAL),
                // Screen rect for now; mapped to frame pixels by `tree`.
                rect: [
                    r.left as i64,
                    r.top as i64,
                    (r.right - r.left) as i64,
                    (r.bottom - r.top) as i64,
                ],
                ..Default::default()
            };
            self.store.push(e.clone());
            if uia::reads_value(control_type, is_password, under_password)
                && !self.late(2 * READ_TIMEOUT_MS)
                && let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                && let Ok(v) = p.CurrentValue()
            {
                out.value = Some(uia::clip_value(&v.to_string()));
            }
            out
        }
    }

    fn patterns(e: &IUIAutomationElement) -> Patterns {
        // SAFETY: pattern queries on a live element; failures mean "not supported".
        unsafe {
            Patterns {
                invoke: e
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .is_ok(),
                toggle: e
                    .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                    .is_ok(),
                selection_item: e
                    .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                    .is_ok(),
                expand_collapse: e
                    .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
                    .is_ok(),
                value: e
                    .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .is_ok(),
                default_action: e
                    .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
                    .and_then(|p| p.CurrentDefaultAction())
                    .is_ok_and(|a| !a.is_empty()),
            }
        }
    }
}

/// A UIA client whose calls give up after a few hundred milliseconds.
fn quick_client() -> Option<IUIAutomation> {
    // SAFETY: COM is initialized by win::init; plain property setters.
    unsafe {
        let uia: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        uia.SetConnectionTimeout(300).ok()?;
        uia.SetTransactionTimeout(300).ok()?;
        uia.cast().ok()
    }
}

fn bstr(r: windows::core::Result<BSTR>) -> String {
    r.map(|s| s.to_string()).unwrap_or_default()
}

/// UIA IsDialog (Windows 10 1809 and later), or the classic dialog class.
fn is_dialog(e: &IUIAutomationElement) -> bool {
    // SAFETY: property reads on a live element.
    unsafe {
        let flagged = e
            .GetCurrentPropertyValue(UIA_IsDialogPropertyId)
            .ok()
            .and_then(|v| bool::try_from(&v).ok())
            .unwrap_or(false);
        flagged || bstr(e.CurrentClassName()) == "#32770"
    }
}

/// The names of a dialog's Text controls (at most 40), never under a
/// password field.
fn dialog_texts(uia: &IUIAutomation, d: &IUIAutomationElement) -> Vec<String> {
    // SAFETY: one FindAll on the dialog, then property reads.
    unsafe {
        let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_TextControlTypeId.0))
        else {
            return Vec::new();
        };
        let Ok(found) = d.FindAll(TreeScope_Descendants, &cond) else {
            return Vec::new();
        };
        let n = found.Length().unwrap_or(0).min(40);
        (0..n)
            .filter_map(|i| found.GetElement(i).ok())
            .filter(|t| !t.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(true))
            .map(|t| bstr(t.CurrentName()))
            .filter(|s| !s.trim().is_empty())
            .collect()
    }
}

fn map_rects(e: &mut UiaElement, region: [f64; 4], frame: [u32; 2]) {
    let r = e.rect;
    e.rect = uia::frame_rect([r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64], region, frame);
    for c in &mut e.children {
        map_rects(c, region, frame);
    }
}

/// A page in the own window of the app `pid` is the app's, though another
/// program draws it (`draws`: whether a process is that program).
fn owned_by(e: &mut UiaElement, pid: u32, draws: &mut HashMap<u32, bool>) {
    let p = e.process_id;
    if p != pid && *draws.entry(p).or_insert_with(|| probe::draws_web_views(p)) {
        e.process_id = pid;
    }
    for c in &mut e.children {
        owned_by(c, pid, draws);
    }
}

impl Accessibility for WinAx {
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.store.clear();
        self.last.clear();
        if probe::start_time(target.pid) != Some(target.start_time) {
            return Err("uia: the target app exited".into());
        }
        // Only the target's own top-level windows: no other process is read.
        // File Explorer's desktop and taskbars are left out (winlist::ax_windows).
        let windows = probe::windows();
        let classes: Vec<(isize, String)> = winlist::paint_order(&windows, target)
            .into_iter()
            .rev()
            .map(|(hwnd, _)| (hwnd, probe::class_name(probe::hwnd(hwnd))))
            .collect();
        let classes: Vec<(isize, &str)> = classes.iter().map(|(h, c)| (*h, c.as_str())).collect();
        let began = Instant::now();
        for hwnd in winlist::ax_windows(&classes) {
            if began.elapsed() > ALL_WINDOWS {
                break;
            }
            // A Store app is read from its CoreWindow: the frame around it
            // belongs to the frame host, and to_ax drops other processes' nodes.
            let (pid, root) = probe::owner_of(probe::hwnd(hwnd));
            if pid != target.pid {
                continue; // changed owner between the list and the read
            }
            let Some(mut e) = self.window(root, pid) else {
                continue; // closed between the list and the read, or silent
            };
            map_rects(&mut e, region, frame);
            self.last.push(e);
        }
        let start = probe::memo_start_time();
        Ok(self.last.iter().map(|e| uia::to_ax(e, &start)).collect())
    }

    fn front_tree(&mut self, region: [f64; 4], frame: [u32; 2]) -> Option<(TargetBinding, Vec<AxNode>)> {
        self.store.clear();
        self.last.clear();
        // SAFETY: a plain read; the handle is only looked at below.
        let front = unsafe { GetForegroundWindow() };
        if front.0.is_null() || probe::is_own_window(front) {
            return None;
        }
        let (pid, root) = probe::owner_of(front);
        if pid == 0 || probe::is_own_pid(pid) {
            return None;
        }
        let owner = TargetBinding {
            pid,
            start_time: probe::start_time(pid)?,
        };
        let mut e = self.window(root, pid)?;
        map_rects(&mut e, region, frame);
        let node = uia::to_ax(&e, &probe::memo_start_time());
        // Nothing of it may be acted on: that needs a bound target.
        self.store.clear();
        Some((owner, vec![node]))
    }

    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        let start = probe::memo_start_time();
        let found = uia::locate(&self.last, element, &start, target)
            .ok_or("stale_target")?
            .clone();
        let live = self.store.get(found.handle).ok_or("stale_target")?.clone();
        // SAFETY: a plain setter on this thread's client.
        let _ = unsafe { self.uia.SetTransactionTimeout(ACT_TIMEOUT_MS) };
        let mut e = found;
        e.patterns = Self::patterns(&live);
        // The current text, to append to (never read for a password field:
        // plan_act refuses those before anything is read or written).
        let current = if matches!(action, AxAction::Insert(_)) && !e.is_password {
            // SAFETY: ValuePattern on a live, non-password element of the target.
            unsafe {
                let p = live
                    .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .ok();
                if let Some(p) = &p
                    && p.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(true)
                {
                    return Err("bad_command: the field is read-only".into());
                }
                p.and_then(|p| p.CurrentValue().ok()).map(|v| v.to_string())
            }
        } else {
            None
        };
        let act = uia::plan_act(&e, action, current.as_deref(), self.background)?;
        // SAFETY: pattern calls on a live element of the bound target.
        unsafe {
            match &act {
                UiaAct::Invoke => live
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .and_then(|p| p.Invoke()),
                UiaAct::Toggle => live
                    .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                    .and_then(|p| p.Toggle()),
                UiaAct::Select => live
                    .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                    .and_then(|p| p.Select()),
                UiaAct::Expand => live
                    .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
                    .and_then(|p| p.Expand()),
                UiaAct::DefaultAction => live
                    .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
                    .and_then(|p| p.DoDefaultAction()),
                UiaAct::Focus => live.SetFocus(),
                UiaAct::SetValue(v) => live
                    .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .and_then(|p| p.SetValue(&BSTR::from(v.as_str()))),
            }
        }
        .map_err(err("act"))?;
        Ok(act.via())
    }

    /// The element with keyboard focus (UIA GetFocusedElement): the bound
    /// target's only, else the app in front's (never Heffy's own).
    /// Its role, name, dialog and the file name of its program are read
    /// (the brain asks before a Return into a terminal); its value never is.
    fn focused(&mut self, target: Option<TargetBinding>) -> Option<Focused> {
        let uia = self.quick.clone().or_else(|| self.uia.cast().ok())?;
        // SAFETY: UIA client calls on this thread (COM initialized by win::init).
        unsafe {
            let e = uia.GetFocusedElement().ok()?;
            let pid = e.CurrentProcessId().ok()? as u32;
            let window = GetForegroundWindow();
            match target {
                Some(t) if pid != t.pid || probe::start_time(pid) != Some(t.start_time) => return None,
                // Never Heffy's own: its process, its brain, or a page in
                // its panel (WebView2 elements belong to msedgewebview2.exe,
                // but the window in front is Heffy's).
                None if pid == 0 || probe::is_own_pid(pid) || probe::is_own_window(window) => return None,
                _ => {}
            }
            let mut focused = report(&uia, &e, pid, window, target);
            let program = focused.program.as_deref();
            // GetWindowTextW reads the cached caption of another process without sending a message.
            if uia::browser_caption(program).is_some()
                && window == GetForegroundWindow()
                && pid != std::process::id()
                && probe::pid_of(window) == pid
            {
                focused.page = uia::known_page(program, &probe::title(window.0 as isize));
            }
            Some(focused)
        }
    }

    fn at(&mut self, at: [f64; 2], target: Option<TargetBinding>) -> Option<Focused> {
        let uia = self.quick.clone().or_else(|| self.uia.cast().ok())?;
        if !(at[0].is_finite() && at[1].is_finite()) {
            return None;
        }
        let pt = POINT {
            x: at[0].round() as i32,
            y: at[1].round() as i32,
        };
        // SAFETY: UIA client calls on this thread (COM initialized by win::init).
        unsafe {
            // Never Heffy's own: its panel, overlay or a page in its WebView2.
            let window = WindowFromPoint(pt);
            if probe::is_own_window(window) {
                return None;
            }
            let e = uia.ElementFromPoint(pt).ok()?;
            let pid = e.CurrentProcessId().ok()? as u32;
            match target {
                Some(t) if pid != t.pid || probe::start_time(pid) != Some(t.start_time) => return None,
                None if pid == 0 || probe::is_own_pid(pid) => return None,
                _ => {}
            }
            Some(report(&uia, &e, pid, window, target))
        }
    }

    fn names_points(&self) -> bool {
        true
    }
}

/// What `focused` and `at` report about element `e` of process `pid`: its
/// role and name (else its nearest named ancestor's), the dialog around it,
/// and its program (without a target, falling back to the program of
/// `window`). Never a value.
///
/// # Safety
/// UIA client calls on this thread (COM initialized by win::init).
unsafe fn report(
    uia: &IUIAutomation,
    e: &IUIAutomationElement,
    pid: u32,
    window: HWND,
    target: Option<TargetBinding>,
) -> Focused {
    unsafe {
        let control_type = e.CurrentControlType().map(|c| c.0).unwrap_or(0);
        // Unknown: treat as a password field.
        let is_password = e.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(true);
        let name = bstr(e.CurrentName());
        let help = bstr(e.CurrentHelpText());
        let mut ancestors = Vec::new();
        if let (Ok(walker), Ok(root)) = (uia.ControlViewWalker(), uia.GetRootElement()) {
            let mut at = walker.GetParentElement(e).ok();
            while let Some(p) = at {
                if ancestors.len() >= uia::FOCUS_ANCESTORS || uia.CompareElements(&p, &root).is_ok_and(|b| b.as_bool())
                {
                    break;
                }
                // Only the same app's ancestors (a Store app's frame is the host's).
                if p.CurrentProcessId().ok() != Some(pid as i32) {
                    break;
                }
                let dialog = is_dialog(&p);
                let found_dialog = ancestors.iter().any(|a: &FocusAncestor| a.dialog);
                ancestors.push(FocusAncestor {
                    control_type: p.CurrentControlType().map(|c| c.0).unwrap_or(0),
                    name: bstr(p.CurrentName()),
                    dialog,
                    texts: if dialog && !found_dialog {
                        dialog_texts(uia, &p)
                    } else {
                        Vec::new()
                    },
                });
                at = walker.GetParentElement(&p).ok();
            }
        }
        let mut focused = uia::focus_report(control_type, is_password, &name, &help, &ancestors);
        focused.program = uia::focus_program(target, probe::image_path(pid), || {
            probe::image_path(probe::pid_of(window))
        });
        focused
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    use super::super::secure::frame_windows;
    use super::*;

    /// How many elements there are, and how many of them belong to `pid`.
    fn count(e: &UiaElement, pid: u32) -> (usize, usize) {
        e.children
            .iter()
            .map(|c| count(c, pid))
            .fold((1, usize::from(e.process_id == pid)), |a, b| (a.0 + b.0, a.1 + b.1))
    }

    /// The controls of this desktop's visible windows, read only: prints how
    /// long each window took and how many elements it has, never a name. The
    /// session waits for a read, so none may take long, and a window that did
    /// not answer is left alone afterwards.
    #[test]
    fn no_window_holds_the_session_up() {
        // SAFETY: this test thread's own apartment.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut ax = WinAx::new(true).expect("UI Automation");
        let region = [-100_000.0, -100_000.0, 200_000.0, 200_000.0];
        for w in &frame_windows(None, region).expect("the window list") {
            let (pid, root) = probe::owner_of(probe::hwnd(w.hwnd));
            let web = probe::hosts_web_view(probe::hwnd(root));
            ax.store.clear();
            let at = Instant::now();
            let found = ax.window(root, pid);
            let took = at.elapsed();
            let (all, own) = found.as_ref().map_or((0, 0), |e| count(e, pid));
            let what = if web { ", a web view in it" } else { "" };
            eprintln!(
                "{took:>8.0?} {all:>5} elements, {own} its own: {}{what}",
                probe::class_of(w.hwnd)
            );
            assert!(took < Duration::from_secs(8), "{}", probe::class_of(w.hwnd));
            if web && found.is_some() {
                assert_eq!(all, own, "the pages in it are the app's");
            }
            if found.is_none() && took >= Duration::from_millis(READ_TIMEOUT_MS.into()) {
                let at = Instant::now();
                assert!(ax.window(root, pid).is_none());
                assert!(at.elapsed() < Duration::from_millis(100), "left alone for a while");
            }
        }
    }
}
