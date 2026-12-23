//! Password fields out of frames, the decisions (as the macOS client's
//! `SecureFieldMask`): the bounds of password fields are blacked out of
//! every frame before it is encoded; their values are never read.
//!
//! - **The focused field fails closed.** Every frame asks UI Automation for
//!   the focused element (of any app on the full screen; in Private mode
//!   when it is in the bound app's window, [`focus_counts`]). A password
//!   field there is masked. When UI Automation cannot tell (an error, a
//!   timeout, IsPassword unreadable or not supported by a control that can
//!   take text, [`is_password`]) the element is blacked out whole; only
//!   when it has no usable bounds is the frame held: not sent at all.
//!   A classic console's text is plain ([`plain_console`], N4).
//! - **Other password fields fail closed too (S9).** A background scan of
//!   every window the frame shows (every visible window of the captured
//!   monitor on the full screen, [`screen_windows`]; the bound app's windows
//!   in Private mode) looks for IsPassword elements, window by window, and
//!   keeps what it found per window ([`seen`], [`ttl_ms`]: the foreground
//!   window for [`FRONT_TTL_MS`], others for [`OTHER_TTL_MS`], longer when the
//!   window takes long to scan, a window that opened or moved at once). A
//!   frame waits for the windows it shows, up to [`FRONT_WAIT_MS`] for the
//!   foreground one and up to [`OTHERS_WAIT_MS`] for the rest ([`wait_left`]);
//!   a window that is still not scanned then, could not be scanned (a hung
//!   app, an error) or is past [`MAX_SCAN_WINDOWS`] is blacked out where it is
//!   visible, and the rest of the frame is sent ([`scan_rects`], N5).
//!
//! Limits: apps that do not report their fields to UI Automation, custom
//! controls, and content that scrolls inside a window that did not move
//! since its last scan (at most its time to live old). `win::secure` asks
//! Windows; this module decides and paints.

use crate::frame::Bgra;

pub const HOLD_UNKNOWN: &str = "frame held: the focused element may be a password field and could not be checked";
pub const HOLD_NO_BOUNDS: &str = "frame held: the focused password field has no bounds";
pub const HOLD_NO_UIA: &str = "frame held: UI Automation is unavailable, so password fields cannot be hidden";
pub const HOLD_SCAN_FAILED: &str = "frame held: the windows on screen could not be listed";

/// How often a window that is due for a new scan may be asked for again.
pub const SCAN_EVERY_MS: u64 = 500;
/// How long the scan of the foreground window is used, and of the others
/// ([`ttl_ms`]: longer for a window that is slow to scan).
pub const FRONT_TTL_MS: u64 = 1000;
pub const OTHER_TTL_MS: u64 = 5000;
/// How long a frame waits for the scan of the foreground window (N1): the
/// first frame after a pause has no fresh scan yet, and a frame with the
/// window in use blacked out is of no use to the model. Most windows take
/// 30 to 150 ms.
pub const FRONT_WAIT_MS: u64 = 4000;
/// How long a frame waits for the windows behind it: one slow app there
/// (WhatsApp took 4.7 s) must not hold every step.
pub const OTHERS_WAIT_MS: u64 = 500;
/// Pixels added around every masked field (rounding, focus rings).
pub const PAD: f64 = 2.0;
/// Bounds beyond this are not a field on any screen.
const MAX_COORD: f64 = 1.0e6;
/// The most windows of one frame that are scanned; the ones past it (after
/// the covered ones are left out) are blacked out where they are visible.
pub const MAX_SCAN_WINDOWS: usize = 48;

/// What UI Automation answered for IsPassword, asked with ignoreDefault
/// (`GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, TRUE)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordProp {
    Yes,
    No,
    /// The provider does not implement it: the plain read would say false.
    NotSupported,
    /// An error, a timeout, or a value that is not a boolean.
    Unreadable,
}

/// UI Automation control types that never take typed text: button,
/// calendar, check box, hyperlink, image, list item, menu, menu bar, menu
/// item, progress bar, radio button, scroll bar, slider, spinner, status
/// bar, tab, tab item, tool bar, tool tip, tree item, header item, split
/// button, thumb, title bar, separator.
const NEVER_TEXT: [i32; 25] = [
    50000, 50001, 50002, 50005, 50006, 50007, 50009, 50010, 50011, 50012, 50013, 50014, 50015, 50016, 50017, 50018,
    50019, 50021, 50022, 50024, 50035, 50031, 50027, 50037, 50038,
];

/// Whether the focused element is a password field: None when it cannot be
/// told. "Not supported" counts as not a password only for a control that
/// never takes text; an edit, document, pane, window, custom control or a
/// type it does not know may be a field drawn by the app itself (S9).
pub fn is_password(answer: PasswordProp, control_type: Option<i32>) -> Option<bool> {
    match answer {
        PasswordProp::Yes => Some(true),
        PasswordProp::No => Some(false),
        PasswordProp::NotSupported if control_type.is_some_and(|t| NEVER_TEXT.contains(&t)) => Some(false),
        PasswordProp::NotSupported | PasswordProp::Unreadable => None,
    }
}

/// Private mode: whether the focused element is in the bound app's frames.
/// `element_is_target`: its process is the target; `foreground_is_target`:
/// the owner of the foreground top-level window is (None: not readable).
/// WebView2 content (new Outlook, Teams) runs in msedgewebview2.exe inside
/// the target's window, so the element's process alone is not enough (S9a):
/// the focus is left out only when both are known to be another app.
pub fn focus_counts(element_is_target: Option<bool>, foreground_is_target: Option<bool>) -> bool {
    !(element_is_target == Some(false) && foreground_is_target == Some(false))
}

/// One window a frame shows: raw HWND, global bounds `[x, y, w, h]`, and
/// the parts of it the frame shows (what no opaque window above hides),
/// which are blacked out when it cannot be scanned.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanWindow {
    pub hwnd: isize,
    pub pid: u32,
    pub rect: [f64; 4],
    pub visible: Vec<[f64; 4]>,
}

/// A visible window that may be in a whole-screen frame, topmost first.
/// `covers`: opaque, so what lies wholly under it is not in the frame
/// (`winlist::RawWindow::covers`: never a layered, DirectComposition,
/// shaped or cloaked window, N3).
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub hwnd: isize,
    pub pid: u32,
    pub rect: [f64; 4],
    pub covers: bool,
}

fn intersect(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// `r` without `cut`: up to four rects.
fn subtract(r: [f64; 4], cut: [f64; 4]) -> Vec<[f64; 4]> {
    let Some(c) = intersect(r, cut) else {
        return vec![r];
    };
    let (rx1, ry1, cx1, cy1) = (r[0] + r[2], r[1] + r[3], c[0] + c[2], c[1] + c[3]);
    let mut out = Vec::new();
    if c[1] > r[1] {
        out.push([r[0], r[1], r[2], c[1] - r[1]]);
    }
    if cy1 < ry1 {
        out.push([r[0], cy1, r[2], ry1 - cy1]);
    }
    if c[0] > r[0] {
        out.push([r[0], c[1], c[0] - r[0], c[3]]);
    }
    if cx1 < rx1 {
        out.push([cx1, c[1], rx1 - cx1, c[3]]);
    }
    out
}

/// More pieces than this and the whole rect stands for them (blacking out
/// more, never less).
const MAX_PIECES: usize = 64;

/// The parts of `rect` that no rect in `above` hides.
pub fn visible_parts(rect: [f64; 4], above: &[[f64; 4]]) -> Vec<[f64; 4]> {
    let mut parts = vec![rect];
    for a in above {
        parts = parts.into_iter().flat_map(|p| subtract(p, *a)).collect();
        if parts.len() > MAX_PIECES {
            return vec![rect];
        }
    }
    parts
}

/// The windows a whole-screen frame of `region` shows (S9b): every
/// candidate that meets the region, topmost first, except one that the
/// opaque windows above it hide wholly; each with the parts of it the frame
/// shows.
pub fn screen_windows(candidates: &[Candidate], region: [f64; 4]) -> Vec<ScanWindow> {
    let mut out: Vec<ScanWindow> = Vec::new();
    let mut above: Vec<[f64; 4]> = Vec::new();
    for c in candidates {
        if !usable(c.rect) {
            continue;
        }
        let Some(shown) = intersect(c.rect, region) else {
            continue;
        };
        let visible = visible_parts(shown, &above);
        if !visible.is_empty() {
            out.push(ScanWindow {
                hwnd: c.hwnd,
                pid: c.pid,
                rect: c.rect,
                visible,
            });
        }
        if c.covers {
            above.push(c.rect);
        }
    }
    out
}

/// A later layout alone cannot describe the pixels already captured. Retry
/// if ownership, geometry, stacking or visible portions changed (S9b).
pub fn check_capture_windows(before: &[ScanWindow], after: &[ScanWindow]) -> Result<(), &'static str> {
    if before != after {
        return Err("frame held: windows changed during the password check");
    }
    Ok(())
}

/// What the scan found in one window: where the window was, how long ago the
/// scan ended, how long it took, and the password fields (None: the scan of
/// it failed).
#[derive(Debug, Clone, PartialEq)]
pub struct Scanned {
    pub pid: u32,
    pub rect: [f64; 4],
    pub age_ms: u64,
    pub took_ms: u64,
    pub fields: Option<Vec<[f64; 4]>>,
}

/// Where the scan of one window of a frame stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// Scanned where it is now, recently.
    Fresh,
    /// Scanned where it is now; a new scan is due soon.
    Due,
    /// Not scanned yet, moved since, or the scan is too old.
    Pending,
    /// The scan of it failed (an error or a timeout).
    Failed,
    /// It failed a while ago and is tried again; no frame waits for it.
    Retry,
    /// Past [`MAX_SCAN_WINDOWS`]: not scanned.
    TooMany,
}

/// How long the scan of a window is used. A window that takes long to scan
/// is used longer and asked less often: with one limit for all, the scan of
/// a slow app is too old the moment it is done, so the model never sees that
/// app and the scan never rests.
pub fn ttl_ms(front: bool, took_ms: u64) -> u64 {
    if front {
        (took_ms * 4).clamp(FRONT_TTL_MS, 15_000)
    } else {
        (took_ms * 12).clamp(OTHER_TTL_MS, 30_000)
    }
}

/// How long a frame still waits, `waited_ms` after it asked, for the windows
/// it shows (`seen`, the foreground one at `front`): None when every window
/// can be used, or had its time.
pub fn wait_left(seen: &[Seen], front: Option<usize>, waited_ms: u64) -> Option<u64> {
    seen.iter()
        .enumerate()
        .filter(|(_, s)| **s == Seen::Pending)
        .map(|(i, _)| {
            let most = if front == Some(i) {
                FRONT_WAIT_MS
            } else {
                OTHERS_WAIT_MS
            };
            most.saturating_sub(waited_ms)
        })
        .filter(|left| *left > 0)
        .min()
}

/// Where the scan of `w`, the `index`-th window of a frame, stands.
/// `front`: it is the foreground window.
pub fn seen(index: usize, w: &ScanWindow, front: bool, scanned: Option<&Scanned>) -> Seen {
    if index >= MAX_SCAN_WINDOWS {
        return Seen::TooMany;
    }
    let Some(s) = scanned.filter(|s| w.pid != 0 && s.pid == w.pid && s.rect == w.rect) else {
        return Seen::Pending;
    };
    let ttl = ttl_ms(front, s.took_ms);
    match &s.fields {
        None if s.age_ms >= ttl && !front => Seen::Retry,
        _ if s.age_ms >= ttl => Seen::Pending,
        None => Seen::Failed,
        Some(fields) if !fields.iter().copied().all(usable) => Seen::Failed,
        Some(_) if s.age_ms >= ttl / 2 => Seen::Due,
        Some(_) => Seen::Fresh,
    }
}

/// The rects to black out of a frame showing `now` (`front`: the foreground
/// window), from the scan of each window (`look`): the password fields of
/// every window with a usable scan, and the visible parts of every other
/// window (not scanned in time, failed, too many); with the windows blacked
/// out whole (N5).
pub fn scan_rects(
    now: &[ScanWindow],
    front: Option<isize>,
    look: &dyn Fn(isize) -> Option<Scanned>,
) -> (Vec<[f64; 4]>, Vec<isize>) {
    let mut rects = Vec::new();
    let mut whole = Vec::new();
    for (i, w) in now.iter().enumerate() {
        let scanned = look(w.hwnd);
        match seen(i, w, front == Some(w.hwnd), scanned.as_ref()) {
            Seen::Fresh | Seen::Due => rects.extend(scanned.and_then(|s| s.fields).unwrap_or_default()),
            Seen::Pending | Seen::Failed | Seen::Retry | Seen::TooMany => {
                rects.extend(w.visible.iter().copied());
                whole.push(w.hwnd);
            }
        }
    }
    (rects, whole)
}

/// What UI Automation says about the focused element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Focus {
    /// Not a password field (or nothing in the frame has focus).
    Plain,
    /// A password field with these global bounds `[x, y, w, h]`.
    Secure([f64; 4]),
    /// A password field without usable bounds.
    NoBounds,
    /// It could not be checked; its usable bounds when they were read (the
    /// element is then blacked out).
    Unknown(Option<[f64; 4]>),
}

/// Bounds that can be painted: finite, non-empty, on a plausible screen.
pub fn usable(r: [f64; 4]) -> bool {
    r.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD) && r[2] > 0.0 && r[3] > 0.0
}

/// Window classes of the classic console host: its text area answers
/// "not supported" for IsPassword, has no password field, and a password
/// typed into a console program is not echoed (N4).
pub const CONSOLE_CLASSES: [&str; 2] = ["ConsoleWindowClass", "PseudoConsoleWindow"];
const DOCUMENT: i32 = 50030;
const WINDOW: i32 = 50032;

/// The focused element is a classic console's text (or the console window
/// itself): `front_class` is the foreground window's class.
pub fn plain_console(front_class: &str, control_type: Option<i32>) -> bool {
    CONSOLE_CLASSES.contains(&front_class) && matches!(control_type, Some(DOCUMENT | WINDOW))
}

/// The focused element, from what was read: `is_password` None when it
/// could not be read; `bounds` its bounding rectangle when read.
pub fn focus_of(is_password: Option<bool>, bounds: Option<[f64; 4]>) -> Focus {
    match is_password {
        None => Focus::Unknown(bounds.filter(|r| usable(*r))),
        Some(false) => Focus::Plain,
        Some(true) => match bounds {
            Some(r) if usable(r) => Focus::Secure(r),
            _ => Focus::NoBounds,
        },
    }
}

/// The rectangles to black out of a frame, or why it is held. `checks` are
/// the focus reads around the capture (before and after it), `scanned` the
/// [`scan_rects`] for the windows it shows. Held only for a focused element
/// that may be a password field and has no usable bounds.
pub fn verdict(checks: &[Focus], scanned: Vec<[f64; 4]>) -> Result<Vec<[f64; 4]>, &'static str> {
    let mut out = Vec::new();
    for f in checks {
        match f {
            Focus::Plain => {}
            Focus::Secure(r) | Focus::Unknown(Some(r)) => out.push(*r),
            Focus::NoBounds => return Err(HOLD_NO_BOUNDS),
            Focus::Unknown(None) => return Err(HOLD_UNKNOWN),
        }
    }
    out.extend(scanned.into_iter().filter(|r| usable(*r)));
    Ok(out)
}

/// Paint each global rect (padded by [`PAD`]) black in `img`, whose
/// top-left pixel is at global `origin`, one image pixel per global pixel.
pub fn black_out(img: &mut Bgra, origin: [f64; 2], rects: &[[f64; 4]]) {
    let (w, h) = (img.width as i64, img.height as i64);
    for r in rects.iter().filter(|r| usable(**r)) {
        let x0 = ((r[0] - PAD - origin[0]).floor() as i64).clamp(0, w);
        let y0 = ((r[1] - PAD - origin[1]).floor() as i64).clamp(0, h);
        let x1 = ((r[0] + r[2] + PAD - origin[0]).ceil() as i64).clamp(0, w);
        let y1 = ((r[1] + r[3] + PAD - origin[1]).ceil() as i64).clamp(0, h);
        for y in y0..y1 {
            let row = (y * w) as usize * 4;
            for px in img.data[row + x0 as usize * 4..row + x1 as usize * 4].chunks_exact_mut(4) {
                px.copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_focused_password_field_is_masked_and_an_unknown_one_holds_the_frame() {
        let field = [100.0, 50.0, 200.0, 24.0];
        assert_eq!(focus_of(Some(false), None), Focus::Plain);
        assert_eq!(focus_of(Some(true), Some(field)), Focus::Secure(field));
        assert_eq!(focus_of(None, Some(field)), Focus::Unknown(Some(field)));
        assert_eq!(focus_of(None, None), Focus::Unknown(None));
        assert_eq!(focus_of(None, Some([f64::NAN, 0.0, 1.0, 1.0])), Focus::Unknown(None));
        for bad in [
            None,
            Some([0.0, 0.0, 0.0, 10.0]),
            Some([f64::NAN, 0.0, 10.0, 10.0]),
            Some([0.0, 0.0, f64::INFINITY, 10.0]),
            Some([1.0e9, 0.0, 10.0, 10.0]),
        ] {
            assert_eq!(focus_of(Some(true), bad), Focus::NoBounds, "{bad:?}");
        }
        let other = [10.0, 10.0, 50.0, 20.0];
        assert_eq!(verdict(&[Focus::Plain, Focus::Plain], vec![]), Ok(vec![]));
        assert_eq!(
            verdict(&[Focus::Secure(field), Focus::Plain], vec![other]),
            Ok(vec![field, other])
        );
        // N5: an element that could not be checked is blacked out whole
        // when its bounds are known; either read without them holds.
        let pane = [0.0, 0.0, 800.0, 600.0];
        assert_eq!(
            verdict(&[Focus::Plain, Focus::Unknown(Some(pane))], vec![other]),
            Ok(vec![pane, other])
        );
        assert_eq!(
            verdict(&[Focus::Plain, Focus::Unknown(None)], vec![other]),
            Err(HOLD_UNKNOWN)
        );
        assert_eq!(verdict(&[Focus::NoBounds, Focus::Plain], vec![]), Err(HOLD_NO_BOUNDS));
        // A scan's unusable rect is dropped, never painted wrong.
        assert_eq!(verdict(&[Focus::Plain], vec![[f64::NAN; 4], other]), Ok(vec![other]));
    }

    /// N4: a classic console's text area answers "not supported" for
    /// IsPassword; it is plain (a console has no password field and does
    /// not echo a typed password). Other documents stay unknown.
    #[test]
    fn a_classic_console_is_an_ordinary_window() {
        const DOCUMENT: i32 = 50030;
        const WINDOW: i32 = 50032;
        const EDIT: i32 = 50004;
        assert!(plain_console("ConsoleWindowClass", Some(DOCUMENT)));
        assert!(plain_console("ConsoleWindowClass", Some(WINDOW)));
        assert!(plain_console("PseudoConsoleWindow", Some(DOCUMENT)));
        assert!(!plain_console("ConsoleWindowClass", Some(EDIT)));
        assert!(!plain_console("ConsoleWindowClass", None));
        assert!(!plain_console("Chrome_WidgetWin_1", Some(DOCUMENT)));
        assert!(!plain_console("consolewindowclass", Some(DOCUMENT)));
    }

    /// S9: a provider that does not implement IsPassword answers "not
    /// supported" with ignoreDefault; that is not "not a password".
    #[test]
    fn not_supported_is_unknown_unless_the_control_cannot_take_text() {
        const BUTTON: i32 = 50000;
        const EDIT: i32 = 50004;
        const WINDOW: i32 = 50032;
        const CUSTOM: i32 = 50025;
        assert_eq!(is_password(PasswordProp::Yes, Some(BUTTON)), Some(true));
        assert_eq!(is_password(PasswordProp::No, Some(EDIT)), Some(false));
        assert_eq!(is_password(PasswordProp::NotSupported, Some(EDIT)), None);
        assert_eq!(
            is_password(PasswordProp::NotSupported, Some(WINDOW)),
            None,
            "custom-drawn field"
        );
        assert_eq!(is_password(PasswordProp::NotSupported, Some(CUSTOM)), None);
        assert_eq!(is_password(PasswordProp::NotSupported, None), None);
        assert_eq!(
            is_password(PasswordProp::NotSupported, Some(99999)),
            None,
            "a type we do not know"
        );
        assert_eq!(is_password(PasswordProp::NotSupported, Some(BUTTON)), Some(false));
        assert_eq!(is_password(PasswordProp::Unreadable, Some(BUTTON)), None);
        assert_eq!(
            focus_of(is_password(PasswordProp::NotSupported, Some(EDIT)), None),
            Focus::Unknown(None)
        );
    }

    /// S9a: in Private mode the focus counts when it is in the target's
    /// window, also when the element's process is another one (WebView2
    /// content in msedgewebview2.exe inside new Outlook or Teams). It is
    /// left out only when both its process and the foreground window's
    /// owner are known to be other apps.
    #[test]
    fn private_focus_goes_by_the_foreground_window_owner() {
        assert!(focus_counts(Some(true), Some(true)));
        assert!(focus_counts(Some(false), Some(true)), "WebView2 inside the target");
        assert!(focus_counts(Some(true), Some(false)));
        assert!(focus_counts(None, Some(false)));
        assert!(focus_counts(Some(false), None));
        assert!(!focus_counts(Some(false), Some(false)), "another app in front");
    }

    fn w(hwnd: isize, rect: [f64; 4]) -> ScanWindow {
        ScanWindow {
            hwnd,
            pid: 10,
            rect,
            visible: vec![rect],
        }
    }

    #[test]
    fn a_capture_needs_the_same_windows_and_usable_scan_bounds() {
        let a = w(1, [0.0, 0.0, 800.0, 600.0]);
        let stable = std::slice::from_ref(&a);
        assert!(check_capture_windows(stable, stable).is_ok());
        assert!(check_capture_windows(stable, &[]).is_err());
        assert!(check_capture_windows(stable, &[w(1, [5.0, 0.0, 800.0, 600.0])]).is_err());
        let mut other = a.clone();
        other.pid += 1;
        assert!(check_capture_windows(stable, &[other.clone()]).is_err());
        let mut scan = Scanned {
            pid: a.pid,
            rect: a.rect,
            age_ms: 10,
            took_ms: 50,
            fields: Some(vec![]),
        };
        assert_eq!(seen(0, &other, true, Some(&scan)), Seen::Pending);
        for r in [[0.0; 4], [f64::NAN; 4]] {
            scan.fields = Some(vec![r]);
            assert_eq!(
                scan_rects(stable, Some(1), &|_| Some(scan.clone())),
                (vec![a.rect], vec![1])
            );
        }
    }

    #[test]
    fn ordinary_focus_and_bounded_unknowns_still_deliver_frames() {
        let root = [0.0, 0.0, 800.0, 600.0];
        for (answer, kind, masks) in [
            (PasswordProp::No, DOCUMENT, vec![]),
            (PasswordProp::NotSupported, 50007, vec![]), // Explorer list item
            (PasswordProp::NotSupported, WINDOW, vec![root]),
            (PasswordProp::NotSupported, 50033, vec![root]), // pane
            (PasswordProp::Yes, 50004, vec![root]),
        ] {
            let focus = focus_of(is_password(answer, Some(kind)), Some(root));
            assert_eq!(verdict(&[focus, Focus::Plain], vec![]), Ok(masks));
        }
    }

    /// N5: the scan is kept per window. A window scanned where it is now is
    /// used for its time to live (the foreground window for less); one that
    /// opened, moved or whose scan is too old is pending (a frame waits for
    /// it); one whose scan failed, one still pending after the wait and one
    /// past MAX_SCAN_WINDOWS is blacked out where it is visible, and the
    /// rest of the frame is sent.
    #[test]
    fn each_window_is_judged_by_its_own_scan() {
        let a = w(1, [0.0, 0.0, 800.0, 600.0]);
        let field = [10.0, 10.0, 100.0, 20.0];
        let s = |rect: [f64; 4], age_ms: u64, fields: Option<Vec<[f64; 4]>>| Scanned {
            pid: 10,
            rect,
            age_ms,
            took_ms: 50,
            fields,
        };
        let ok = |age| s(a.rect, age, Some(vec![field]));
        assert_eq!(seen(0, &a, false, Some(&ok(100))), Seen::Fresh);
        assert_eq!(seen(0, &a, true, Some(&ok(100))), Seen::Fresh);
        assert_eq!(seen(0, &a, true, Some(&ok(FRONT_TTL_MS / 2))), Seen::Due);
        assert_eq!(
            seen(0, &a, true, Some(&ok(FRONT_TTL_MS))),
            Seen::Pending,
            "front: too old"
        );
        assert_eq!(
            seen(0, &a, false, Some(&ok(FRONT_TTL_MS))),
            Seen::Fresh,
            "behind: still good"
        );
        assert_eq!(seen(0, &a, false, Some(&ok(OTHER_TTL_MS))), Seen::Pending);
        assert_eq!(seen(0, &a, false, None), Seen::Pending, "not scanned yet");
        assert_eq!(
            seen(0, &a, false, Some(&s([5.0, 0.0, 800.0, 600.0], 10, Some(vec![])))),
            Seen::Pending,
            "moved since"
        );
        assert_eq!(seen(0, &a, false, Some(&s(a.rect, 10, None))), Seen::Failed);
        let failed = s(a.rect, OTHER_TTL_MS, None);
        assert_eq!(
            seen(0, &a, false, Some(&failed)),
            Seen::Retry,
            "tried again, nobody waits"
        );
        assert_eq!(
            seen(0, &a, true, Some(&failed)),
            Seen::Pending,
            "the one in use is waited for"
        );
        assert_eq!(
            scan_rects(std::slice::from_ref(&a), None, &|_| Some(failed.clone())).1,
            [1],
            "still black"
        );
        assert_eq!(seen(MAX_SCAN_WINDOWS, &a, false, Some(&ok(10))), Seen::TooMany);

        // A hung window behind the foreground one: only its visible part goes black.
        let front = w(2, [0.0, 0.0, 400.0, 300.0]);
        let hung = ScanWindow {
            hwnd: 3,
            pid: 10,
            rect: [0.0, 0.0, 800.0, 600.0],
            visible: vec![[400.0, 0.0, 400.0, 600.0], [0.0, 300.0, 400.0, 300.0]],
        };
        let fresh = w(4, [900.0, 0.0, 100.0, 100.0]);
        let look = |h: isize| match h {
            2 => Some(s(front.rect, 10, Some(vec![field]))),
            3 => Some(s(hung.rect, 10, None)),
            _ => None,
        };
        let (rects, whole) = scan_rects(&[front.clone(), hung.clone(), fresh.clone()], Some(2), &look);
        assert_eq!(
            rects,
            vec![
                field,
                [400.0, 0.0, 400.0, 600.0],
                [0.0, 300.0, 400.0, 300.0],
                fresh.rect
            ]
        );
        assert_eq!(whole, vec![3, 4], "the failed window and the one not scanned in time");
        assert_eq!(scan_rects(&[], None, &look), (vec![], vec![]));
    }

    /// WhatsApp open on the owner's screen took 4.7 s to scan: its scan was
    /// always too old, every frame waited 1.2 s and showed the model a black
    /// screen. A slow window keeps its scan longer, and is asked again early
    /// enough to have the next one before the last runs out.
    #[test]
    fn a_window_that_is_slow_to_scan_can_still_be_seen() {
        assert_eq!((ttl_ms(true, 60), ttl_ms(false, 60)), (FRONT_TTL_MS, OTHER_TTL_MS));
        assert_eq!((ttl_ms(true, 60_000), ttl_ms(false, 60_000)), (15_000, 30_000));
        let a = w(1, [0.0, 0.0, 800.0, 600.0]);
        for front in [true, false] {
            for took_ms in [900, 1_500, 3_000] {
                let at = |age_ms| Scanned {
                    pid: 10,
                    rect: a.rect,
                    age_ms,
                    took_ms,
                    fields: Some(vec![]),
                };
                let ttl = ttl_ms(front, took_ms);
                assert_eq!(seen(0, &a, front, Some(&at(ttl / 2 - 1))), Seen::Fresh);
                assert_eq!(seen(0, &a, front, Some(&at(ttl / 2))), Seen::Due);
                assert!(
                    ttl / 2 + took_ms <= ttl,
                    "asked again at half time, the next scan is there before this one is too old"
                );
                assert_eq!(seen(0, &a, front, Some(&at(ttl))), Seen::Pending);
            }
        }
    }

    /// The window in use gets the time it needs, because a frame without it is
    /// useless; the ones behind it hold a frame only briefly.
    #[test]
    fn a_frame_waits_long_only_for_the_window_in_use() {
        use Seen::{Due, Failed, Fresh, Pending, Retry, TooMany};
        assert_eq!(wait_left(&[Fresh, Due, Failed, Retry, TooMany], Some(0), 0), None);
        assert_eq!(wait_left(&[], None, 0), None);
        assert_eq!(wait_left(&[Pending, Fresh], Some(0), 0), Some(FRONT_WAIT_MS));
        assert_eq!(wait_left(&[Pending, Pending], Some(0), 0), Some(OTHERS_WAIT_MS));
        assert_eq!(wait_left(&[Fresh, Pending], Some(0), 200), Some(OTHERS_WAIT_MS - 200));
        assert_eq!(wait_left(&[Fresh, Pending], Some(0), OTHERS_WAIT_MS), None);
        assert_eq!(
            wait_left(&[Pending, Pending], Some(0), OTHERS_WAIT_MS),
            Some(FRONT_WAIT_MS - OTHERS_WAIT_MS),
            "the one behind had its time, the one in use has not"
        );
        assert_eq!(wait_left(&[Pending, Pending], Some(0), FRONT_WAIT_MS), None);
        assert_eq!(wait_left(&[Pending], None, OTHERS_WAIT_MS), None, "nothing in front");
    }

    /// S9b: on the whole screen every visible window of the captured monitor
    /// is scanned, topmost first; a window the opaque windows above it hide
    /// wholly is not in the frame and is skipped; each keeps the parts of it
    /// the frame shows.
    #[test]
    fn the_whole_screen_scans_every_window_of_the_monitor() {
        let monitor = [0.0, 0.0, 1920.0, 1080.0];
        let c = |hwnd: isize, rect: [f64; 4], covers: bool| Candidate {
            hwnd,
            pid: 10,
            rect,
            covers,
        };
        let picked = screen_windows(
            &[
                c(1, [100.0, 100.0, 300.0, 200.0], true),    // a dialog in front
                c(2, [0.0, 0.0, 1920.0, 1040.0], true),      // a maximized app
                c(3, [50.0, 50.0, 600.0, 400.0], true),      // under the maximized one
                c(4, [2000.0, 0.0, 800.0, 600.0], true),     // on the other monitor
                c(5, [0.0, 1040.0, 1920.0, 40.0], true),     // the taskbar
                c(6, [-10.0, -10.0, 1940.0, 1100.0], false), // a see-through window, under them all
                c(7, [1900.0, 0.0, 100.0, 100.0], false),    // half on this monitor, half under the app
            ],
            monitor,
        );
        let hwnds: Vec<isize> = picked.iter().map(|w| w.hwnd).collect();
        assert_eq!(
            hwnds,
            [1, 2, 5],
            "the maximized app and the taskbar hide 3, 6 and 7 together"
        );
        assert_eq!(picked[0].visible, vec![[100.0, 100.0, 300.0, 200.0]]);
        // The maximized app shows around the dialog.
        assert_eq!(picked[1].visible.len(), 4);
        let area = |v: &[[f64; 4]]| v.iter().map(|r| r[2] * r[3]).sum::<f64>();
        assert_eq!(area(&picked[1].visible), 1920.0 * 1040.0 - 300.0 * 200.0);
        // A see-through window (a layered overlay over the whole monitor,
        // N3) covers nothing: everything under it is scanned.
        let under_glass = screen_windows(
            &[
                c(1, [0.0, 0.0, 1920.0, 1080.0], false),
                c(2, [10.0, 10.0, 100.0, 100.0], true),
            ],
            monitor,
        );
        assert_eq!(under_glass.len(), 2);
        // Wholly hidden by two windows together: not in the frame.
        let split = screen_windows(
            &[
                c(1, [0.0, 0.0, 960.0, 1080.0], true),
                c(2, [960.0, 0.0, 960.0, 1080.0], true),
                c(3, [500.0, 500.0, 900.0, 300.0], true),
            ],
            monitor,
        );
        assert_eq!(split.iter().map(|w| w.hwnd).collect::<Vec<_>>(), [1, 2]);
        // Many windows are all listed; the ones past the cap are blacked out.
        let many: Vec<Candidate> = (0..(MAX_SCAN_WINDOWS as isize + 1))
            .map(|i| c(i + 1, [i as f64 * 10.0, 0.0, 5.0, 5.0], true))
            .collect();
        assert_eq!(screen_windows(&many, monitor).len(), MAX_SCAN_WINDOWS + 1);
    }

    #[test]
    fn visible_parts_never_lose_an_uncovered_pixel() {
        let r = [0.0, 0.0, 100.0, 100.0];
        assert_eq!(visible_parts(r, &[]), vec![r]);
        assert!(visible_parts(r, &[[-5.0, -5.0, 200.0, 200.0]]).is_empty());
        assert_eq!(visible_parts(r, &[[200.0, 0.0, 10.0, 10.0]]), vec![r]);
        let hole = visible_parts(r, &[[25.0, 25.0, 50.0, 50.0]]);
        assert_eq!(hole.iter().map(|p| p[2] * p[3]).sum::<f64>(), 10_000.0 - 2_500.0);
        // Every pixel centre outside the cut is in exactly one part.
        for y in 0..100 {
            for x in 0..100 {
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let inside = |p: &[f64; 4]| px >= p[0] && px < p[0] + p[2] && py >= p[1] && py < p[1] + p[3];
                let n = hole.iter().filter(|p| inside(p)).count();
                let cut = (25.0..75.0).contains(&px) && (25.0..75.0).contains(&py);
                assert_eq!(n, usize::from(!cut), "({x},{y})");
            }
        }
        // Too many pieces: the whole rect, never less.
        let comb: Vec<[f64; 4]> = (0..60).map(|i| [i as f64 * 1.5, i as f64 * 1.5, 1.0, 1.0]).collect();
        assert_eq!(visible_parts(r, &comb), vec![r]);
    }

    #[test]
    fn black_out_paints_the_padded_rect_in_frame_pixels_only() {
        let mut img = Bgra::black(40, 30);
        for px in img.data.chunks_exact_mut(4) {
            px.copy_from_slice(&[200, 200, 200, 255]);
        }
        // The frame starts at global (1000, 500); the field is at (1010, 510) 5x4.
        black_out(&mut img, [1000.0, 500.0], &[[1010.0, 510.0, 5.0, 4.0]]);
        let at = |img: &Bgra, x: u32, y: u32| img.data[((y * 40 + x) * 4) as usize];
        for y in 8..16 {
            for x in 8..17 {
                assert_eq!(at(&img, x, y), 0, "({x},{y}) inside the padded field");
            }
        }
        assert_eq!(at(&img, 7, 10), 200);
        assert_eq!(at(&img, 17, 10), 200);
        assert_eq!(at(&img, 10, 7), 200);
        assert_eq!(at(&img, 10, 16), 200);
        // Partly off the frame, wholly off it, and hostile values: no panic.
        black_out(&mut img, [1000.0, 500.0], &[[990.0, 490.0, 15.0, 15.0]]);
        assert_eq!(at(&img, 0, 0), 0);
        black_out(
            &mut img,
            [1000.0, 500.0],
            &[
                [5000.0, 5000.0, 10.0, 10.0],
                [f64::NAN, 0.0, 1.0, 1.0],
                [0.0, 0.0, -5.0, 3.0],
            ],
        );
        assert_eq!(img.data.len(), 40 * 30 * 4);
    }
}
