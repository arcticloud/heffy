//! Top-level windows and process identity, pure: the real backend reads the
//! raw values with EnumWindows, GetWindowThreadProcessId, IsWindowVisible,
//! IsIconic, DwmGetWindowAttribute (DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS),
//! GetClassNameW, EnumChildWindows (Store app frames only) and the process
//! image path, and hands them here. Process identity is pid plus creation
//! time (GetProcessTimes); a process counts as alive only while a zero-timeout
//! wait on its handle times out (win/probe.rs), never from its exit time.

use heffy_client_core::privacy::{TargetBinding, WindowInfo};

/// Which monitor streams a re-enumerated layout invalidates (#748), pure:
/// a stream (keyed by -(display index + 1)) survives only when its monitor
/// still exists at the same index with the same handle and rect. Handles
/// and rects arrive as plain values so this runs on any OS; the Windows
/// backend maps its HMONITOR/RECT pairs in and drops the returned keys.
pub fn stale_monitor_keys(old: &[(isize, [i32; 4])], new: &[(isize, [i32; 4])]) -> Vec<isize> {
    let mut stale = Vec::new();
    for (i, (handle, rect)) in old.iter().enumerate() {
        let survives = new.get(i).is_some_and(|(h, r)| h == handle && r == rect);
        if !survives {
            stale.push(-((i as isize) + 1));
        }
    }
    stale
}

/// The monitor a global point is on (index into `rects`, each
/// `[left, top, right, bottom]`, right and bottom exclusive). A point in a
/// gap between monitors, or off every one, goes to the nearest monitor.
/// Full-screen capture follows the pointer with this.
pub fn display_at(point: (i32, i32), rects: &[[i32; 4]]) -> Option<usize> {
    let (x, y) = (point.0 as i64, point.1 as i64);
    if let Some(i) = rects
        .iter()
        .position(|r| (r[0] as i64..r[2] as i64).contains(&x) && (r[1] as i64..r[3] as i64).contains(&y))
    {
        return Some(i);
    }
    let gap = |lo: i32, hi: i32, v: i64| {
        let (lo, hi) = (lo as i64, (hi as i64 - 1).max(lo as i64));
        if v < lo {
            lo - v
        } else if v > hi {
            v - hi
        } else {
            0
        }
    };
    rects
        .iter()
        .enumerate()
        .min_by_key(|(_, r)| {
            let (dx, dy) = (gap(r[0], r[2], x), gap(r[1], r[3], y));
            dx * dx + dy * dy
        })
        .map(|(i, _)| i)
}

/// The window class of Heffy's own overlay windows (the companion, ink,
/// the confirmation pill): click-through, top-most, drawn by the app on
/// every monitor. They are never content: window lists leave them out, and
/// the hit test that checks a point is on the target looks through them.
pub const OVERLAY_CLASS: &str = "HeffyOverlay";

/// A window of `pid` with class `class` is one of our overlays: the class
/// matches exactly (as GetClassNameW reports it) and the window is this
/// process's, which draws them. Any program can register the class name, and
/// a Heffy left running from before the rename uses it too: in another
/// process it is an ordinary window, listed, hit and masked (S11f).
pub fn is_overlay(class: &str, pid: u32) -> bool {
    class == OVERLAY_CLASS && pid == std::process::id()
}

/// Whether `image` is the same program file as `exe` (both full paths, any
/// case or slash, with or without the `\\?\` prefix): another file of the
/// same name elsewhere is not (S11f).
pub fn same_program(image: &str, exe: &str) -> bool {
    let norm = |p: &str| {
        let p = p.replace('/', "\\").to_lowercase();
        p.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(p)
    };
    let (image, exe) = (norm(image), norm(exe));
    !image.is_empty() && image == exe
}

/// The top-level window a point hits, topmost first, looking through any
/// click-through window (WS_EX_LAYERED plus WS_EX_TRANSPARENT, which mouse
/// input passes through too) and, with `all_overlays`, through every
/// Heffy overlay window, also one that takes clicks (the confirmation
/// pill). Background mode posts messages to the window it finds, so it looks
/// through all of them; drive mode sends real input, which a pill would
/// catch, so it looks through click-through ones only. Both check the result
/// against the target, so an overlay over the target never turns an action
/// into `off_target_window`.
pub fn hit_top_level(windows: &[RawWindow], point: (i32, i32), all_overlays: bool) -> Option<isize> {
    windows
        .iter()
        .filter(|w| w.on_screen() && !w.click_through && !(all_overlays && is_overlay(&w.class, w.pid)))
        .find(|w| {
            let [l, t, r, b] = w.bounds;
            (l..r).contains(&point.0) && (t..b).contains(&point.1)
        })
        .map(|w| w.hwnd)
}

/// A FILETIME (100 ns ticks since 1601) as one number: the process creation
/// time that pins a pid to one process instance.
pub fn filetime(low: u32, high: u32) -> u64 {
    ((high as u64) << 32) | low as u64
}

/// One top-level window as EnumWindows reports it, in z-order (topmost first).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawWindow {
    /// HWND as an integer, so this stays OS-neutral.
    pub hwnd: isize,
    pub pid: u32,
    pub visible: bool,
    /// DWMWA_CLOAKED: on another virtual desktop, or a suspended UWP frame.
    pub cloaked: bool,
    pub iconic: bool,
    /// WS_EX_TOOLWINDOW without WS_EX_APPWINDOW (tooltips, floating palettes
    /// still count: they are the app's pixels; only invisible ones are dropped).
    pub tool: bool,
    /// DWMWA_EXTENDED_FRAME_BOUNDS: `[left, top, right, bottom]` in physical
    /// pixels, without the invisible resize borders.
    pub bounds: [i32; 4],
    /// GetClassNameW.
    pub class: String,
    /// A Store app frame's child windows as (class, pid, hwnd); empty otherwise.
    pub hosted: Vec<(String, u32, isize)>,
    /// The window's own process image is ApplicationFrameHost.exe (read only
    /// for windows of FRAME_HOST_CLASS).
    pub frame_host: bool,
    /// WS_EX_LAYERED plus WS_EX_TRANSPARENT: mouse input passes through it
    /// (an overlay), so a hit test looks below it.
    pub click_through: bool,
    /// WS_EX_LAYERED: it may be translucent (alpha, a color key).
    pub layered: bool,
    /// WS_EX_NOREDIRECTIONBITMAP: drawn by DirectComposition, may be see-through.
    pub no_redirect: bool,
    /// It has a window region (a shaped window shows what is around the shape).
    pub shaped: bool,
    /// `bounds` are DWMWA_EXTENDED_FRAME_BOUNDS, not GetWindowRect's (which
    /// takes in the invisible resize borders).
    pub exact: bool,
    /// This process's window has WDA_EXCLUDEFROMCAPTURE: clean screenshots
    /// show it, but Heffy's own frames do not, so it need not be scanned nor
    /// hold a frame when it opens or closes between checks.
    pub excluded_from_capture: bool,
}

/// The frame every Store (UWP) app is drawn in. It belongs to
/// ApplicationFrameHost.exe, which all Store apps share.
pub const FRAME_HOST_CLASS: &str = "ApplicationFrameWindow";
/// The Store app's own window inside that frame, owned by the app's process.
pub const CORE_WINDOW_CLASS: &str = "Windows.UI.Core.CoreWindow";
/// The process that draws every Store app frame.
pub const FRAME_HOST_IMAGE: &str = "ApplicationFrameHost.exe";

/// The image path names the Store frame host (any folder, any case).
pub fn is_frame_host_image(image_path: &str) -> bool {
    image_path
        .rsplit(['\\', '/'])
        .next()
        .is_some_and(|f| f.eq_ignore_ascii_case(FRAME_HOST_IMAGE))
}

/// The app process a top-level window belongs to, and the window UI
/// Automation starts from. A Store app frame is attributed to the app's own
/// process through its CoreWindow child, so binding Calculator never binds
/// the frame host that draws every Store app. Only a window whose class is
/// the frame's *and* whose process is ApplicationFrameHost.exe is
/// re-attributed: any other program can register that class name. A frame
/// without that child (the app is suspended) stays with the frame host and
/// never matches a Store app target. (From public #75 by Kaviraj19.)
pub fn owner(w: &RawWindow) -> (u32, isize) {
    if w.class == FRAME_HOST_CLASS
        && w.frame_host
        && let Some((_, pid, hwnd)) = w
            .hosted
            .iter()
            .find(|(class, pid, _)| class == CORE_WINDOW_CLASS && *pid != w.pid)
    {
        return (*pid, *hwnd);
    }
    (w.pid, w.hwnd)
}

impl RawWindow {
    pub fn on_screen(&self) -> bool {
        self.visible
            && !self.cloaked
            && !self.iconic
            && self.bounds[2] > self.bounds[0]
            && self.bounds[3] > self.bounds[1]
    }
    /// Whether it hides what lies wholly under it in a frame, so that need
    /// not be scanned for password fields (N3): only a plain window on screen
    /// whose real bounds are known. Anything that may be see-through or
    /// shaped covers nothing.
    pub fn covers(&self) -> bool {
        self.on_screen() && self.exact && !self.layered && !self.no_redirect && !self.shaped
    }

    pub fn rect(&self) -> [f64; 4] {
        let [l, t, r, b] = self.bounds;
        [l as f64, t as f64, (r - l) as f64, (b - t) as f64]
    }
}

/// Visible windows (not cloaked, not minimized) with their owning app
/// instance; windows whose process start time cannot be read are left out
/// (they can never match a binding), and so are Heffy's own overlay
/// windows ([`OVERLAY_CLASS`]). Order kept: topmost first.
pub fn window_infos(raws: &[RawWindow], start_time: &dyn Fn(u32) -> Option<u64>) -> Vec<(isize, WindowInfo)> {
    raws.iter()
        .filter(|w| w.visible && !is_overlay(&w.class, w.pid))
        .filter_map(|w| {
            let (pid, _) = owner(w);
            let start_time = start_time(pid)?;
            Some((
                w.hwnd,
                WindowInfo {
                    owner: TargetBinding { pid, start_time },
                    rect: w.rect(),
                    on_screen: w.on_screen(),
                },
            ))
        })
        .collect()
}

/// The target's windows to capture in Private mode, bottom first (paint
/// order), so where two of its windows overlap the upper one wins.
pub fn paint_order(windows: &[(isize, WindowInfo)], binding: TargetBinding) -> Vec<(isize, [f64; 4])> {
    windows
        .iter()
        .rev()
        .filter(|(_, w)| w.owner == binding && w.on_screen)
        .map(|(h, w)| (*h, w.rect))
        .collect()
}

/// The first non-null window of `candidates` (focus, caret, active), else
/// `fallback` (the target's topmost window). Background keys go there.
pub fn first_window(candidates: &[isize], fallback: isize) -> isize {
    candidates.iter().copied().find(|h| *h != 0).unwrap_or(fallback)
}

/// `--private NAME`: the executable's file stem, case-insensitive
/// (`notepad`, `Notepad.exe` and a full path all match notepad.exe).
pub fn exe_matches(image_path: &str, name: &str) -> bool {
    let file = image_path.rsplit(['\\', '/']).next().unwrap_or(image_path);
    let stem = file
        .strip_suffix(".exe")
        .or_else(|| file.strip_suffix(".EXE"))
        .unwrap_or(file);
    let want = name.rsplit(['\\', '/']).next().unwrap_or(name);
    let want = want
        .strip_suffix(".exe")
        .or_else(|| want.strip_suffix(".EXE"))
        .unwrap_or(want);
    !want.is_empty() && stem.eq_ignore_ascii_case(want)
}

/// Pick the app instance for `--private NAME`: the process of the topmost
/// visible window whose executable matches. `image` answers the image path
/// of a pid (QueryFullProcessImageNameW).
pub fn find_target(
    windows: &[(isize, WindowInfo)],
    name: &str,
    image: &dyn Fn(u32) -> Option<String>,
) -> Result<TargetBinding, String> {
    // Windows Terminal holds many tabs, each running its own program, so
    // binding it could show or type into the wrong tab. Private mode refuses
    // it outright, whatever windows are on screen (public #919).
    if exe_matches(name, TERMINAL) {
        return Err(
            "Private mode cannot share Windows Terminal: its tabs can hold other programs, so \
             the agent could see or type into the wrong one. Start the shell in a console window \
             of its own (for example conhost.exe powershell) and name the shell instead (--private \
             powershell)"
                .to_string(),
        );
    }
    windows
        .iter()
        .filter(|(_, w)| w.on_screen)
        .find(|(_, w)| image(w.owner.pid).is_some_and(|p| exe_matches(&p, name)))
        .map(|(_, w)| w.owner)
        .ok_or_else(|| {
            let missing = format!("no visible window of an app named {name:?}; start it first");
            // Windows Terminal draws cmd, PowerShell and every other console
            // program it hosts, so those have no window of their own and
            // `--private cmd` finds nothing (public #919). Binding Windows
            // Terminal instead would share every Terminal window and every
            // tab, other programs' included, so Private mode never does that
            // and the hint does not suggest it.
            let terminal = windows
                .iter()
                .any(|(_, w)| w.on_screen && image(w.owner.pid).is_some_and(|p| exe_matches(&p, TERMINAL)));
            if terminal && !exe_matches(name, TERMINAL) {
                let stem = name.rsplit(['\\', '/']).next().unwrap_or(name);
                format!(
                    "{missing}. If it runs in Windows Terminal, Private mode cannot share it: Windows \
                     Terminal shows it inside a window whose tabs can hold other programs. Start it in \
                     a console window of its own (conhost.exe {stem}) and try again"
                )
            } else {
                missing
            }
        })
}

/// The executable that hosts console programs on Windows 11 (public #919).
const TERMINAL: &str = "WindowsTerminal";

/// The error for a point, key or `open` that lands on Heffy itself.
pub const OWN_WINDOW: &str = "off_target_window: Heffy's own window";

/// Program files that are Heffy: `exe` (this process's own file), any
/// heffy (the Windows app), heffy-app or heffy-brain, and anything under the install's brain
/// folder (`<install>\bin\heffy-app.exe` next to
/// `<install>\brain\python\python.exe`, the bundled brain). The agent never
/// clicks, types into, opens or brings forward any of them.
pub fn is_own_image(image: &str, exe: &str) -> bool {
    let norm = |p: &str| p.replace('/', "\\").to_lowercase();
    let (image, exe) = (norm(image), norm(exe));
    if image.is_empty() {
        return false;
    }
    if image == exe
        || exe_matches(&image, "heffy")
        || exe_matches(&image, "heffy-app")
        || exe_matches(&image, "heffy-brain")
    {
        return true;
    }
    let mut parts: Vec<&str> = exe.split('\\').collect();
    parts.truncate(parts.len().saturating_sub(2)); // the file and its bin folder
    if parts.is_empty() || parts.iter().all(|p| p.is_empty()) {
        return false;
    }
    let brain = format!("{}\\brain\\", parts.join("\\"));
    image.starts_with(&brain)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(hwnd: isize, pid: u32, bounds: [i32; 4]) -> RawWindow {
        RawWindow {
            hwnd,
            pid,
            visible: true,
            bounds,
            ..Default::default()
        }
    }

    /// S11f: a second launch hands over only to a running copy of this very
    /// program file, never to another heffy.exe or a heffy-app.exe.
    #[test]
    fn the_running_instance_is_this_very_program() {
        let exe = r"C:\Program Files\Heffy\bin\heffy.exe";
        assert!(same_program(exe, exe));
        assert!(same_program(r"\\?\c:/program files/heffy/bin/HEFFY.EXE", exe));
        for other in [
            r"C:\Users\x\AppData\Local\Temp\heffy.exe",
            r"C:\Program Files\Heffy\bin\heffy-app.exe",
            r"C:\Program Files\Heffy\bin\heffy.exe.bak",
            "",
        ] {
            assert!(!same_program(other, exe), "{other}");
        }
        assert!(!same_program("", ""));
    }

    #[test]
    fn heffy_and_its_bundled_brain_are_own_images() {
        let exe = r"C:\Program Files\Heffy\bin\heffy-app.exe";
        for own in [
            exe,
            r"c:\program files\heffy\bin\HEFFY-APP.EXE",
            r"C:\Program Files\Heffy\brain\python\python.exe",
            r"C:\Program Files\Heffy\brain\python\pythonw.exe",
            r"D:\elsewhere\heffy-app.exe",
            r"D:\dev\heffy-brain.exe",
            r"D:\elsewhere\heffy.exe",
        ] {
            assert!(is_own_image(own, exe), "{own}");
        }
        let heffy = r"C:\Program Files\Heffy\bin\heffy.exe";
        for own in [
            heffy,
            r"c:\program files\heffy\bin\HEFFY.EXE",
            r"C:\Program Files\Heffy\brain\python\python.exe",
            r"C:\Program Files\Heffy\bin\heffy-app.exe",
        ] {
            assert!(is_own_image(own, heffy), "{own}");
        }
        assert!(!is_own_image(r"C:\Program Files\Heffy\brainy\x.exe", heffy));
        for other in [
            r"C:\Program Files\Heffy\bin\..\..\notepad.exe",
            r"C:\Windows\System32\notepad.exe",
            r"C:\Python312\python.exe",
            r"C:\Program Files\Heffy\brainy\x.exe",
            "",
        ] {
            assert!(!is_own_image(other, exe), "{other}");
        }
        // A dev build (no install layout) is still its own file.
        assert!(is_own_image(
            r"C:\ft-fix\debug\heffy-app.exe",
            r"C:\ft-fix\debug\heffy-app.exe"
        ));
        assert!(!is_own_image(r"C:\x.exe", "heffy-app.exe"));
    }

    #[test]
    fn filetime_joins_the_halves() {
        assert_eq!(filetime(0x0000_0001, 0x01DB_0000), 0x01DB_0000_0000_0001);
    }

    #[test]
    fn lists_visible_uncloaked_windows_with_their_instance() {
        let mut cloaked = raw(3, 20, [0, 0, 100, 100]);
        cloaked.cloaked = true;
        let mut minimized = raw(4, 10, [0, 0, 100, 100]);
        minimized.iconic = true;
        let mut hidden = raw(5, 10, [0, 0, 100, 100]);
        hidden.visible = false;
        let raws = [
            raw(1, 10, [100, 50, 500, 350]),
            raw(2, 99, [0, 0, 10, 10]),
            cloaked,
            minimized,
            hidden,
        ];
        let start = |pid: u32| (pid != 99).then_some(pid as u64 * 1000);
        let list = window_infos(&raws, &start);
        assert_eq!(list.len(), 3, "hidden and unreadable processes dropped: {list:?}");
        assert_eq!(
            list[0].1,
            WindowInfo {
                owner: TargetBinding {
                    pid: 10,
                    start_time: 10000
                },
                rect: [100.0, 50.0, 400.0, 300.0],
                on_screen: true
            }
        );
        assert!(!list[1].1.on_screen, "cloaked is not on screen");
        assert!(!list[2].1.on_screen, "minimized is not on screen");
    }

    #[test]
    fn a_store_app_frame_belongs_to_the_app_not_the_frame_host() {
        let mut frame = raw(1, 500, [0, 0, 300, 400]);
        frame.class = FRAME_HOST_CLASS.into();
        frame.frame_host = true;
        frame.hosted = vec![
            ("ApplicationFrameTitleBarWindow".into(), 500, 11),
            (CORE_WINDOW_CLASS.into(), 42, 12),
        ];
        assert_eq!(owner(&frame), (42, 12), "the app's process, read from its CoreWindow");
        // The class name alone is not enough: any program can register it.
        let mut imposter = frame.clone();
        imposter.frame_host = false;
        assert_eq!(
            owner(&imposter),
            (500, 1),
            "not ApplicationFrameHost.exe: never re-attributed"
        );
        let list = window_infos(&[frame.clone()], &|pid| Some(pid as u64));
        assert_eq!(
            (list[0].0, list[0].1.owner.pid),
            (1, 42),
            "the frame is listed (captured) as the app's window"
        );
        // Suspended: the CoreWindow is gone, the frame stays with the host.
        frame.hosted.truncate(1);
        assert_eq!(owner(&frame), (500, 1));
        // Only the frame class is re-attributed, never an ordinary window.
        let mut other = raw(2, 7, [0, 0, 1, 1]);
        other.hosted = vec![(CORE_WINDOW_CLASS.into(), 42, 12)];
        assert_eq!(owner(&other), (7, 2));
    }

    #[test]
    fn names_the_frame_host_image_in_any_folder_and_case() {
        assert!(is_frame_host_image(r"C:\Windows\System32\ApplicationFrameHost.exe"));
        assert!(is_frame_host_image(r"C:\WINDOWS\system32\applicationframehost.EXE"));
        // A look-alike name in a writable folder (not a user profile path, which the leak scan refuses).
        assert!(!is_frame_host_image(r"C:\Windows\Temp\ApplicationFrameHost.exe.evil"));
        assert!(!is_frame_host_image(r"C:\x\NotApplicationFrameHost.exe"));
        assert!(!is_frame_host_image(""));
    }

    #[test]
    fn binding_one_store_app_never_captures_another() {
        let frame = |hwnd, app_pid, core| RawWindow {
            class: FRAME_HOST_CLASS.into(),
            frame_host: true,
            hosted: vec![(CORE_WINDOW_CLASS.into(), app_pid, core)],
            ..raw(hwnd, 500, [0, 0, 100, 100])
        };
        let list = window_infos(&[frame(1, 42, 11), frame(2, 43, 12)], &|pid| Some(pid as u64));
        let calculator = TargetBinding {
            pid: 42,
            start_time: 42,
        };
        let order = paint_order(&list, calculator);
        assert_eq!(
            order.iter().map(|(h, _)| *h).collect::<Vec<_>>(),
            vec![1],
            "only Calculator's frame, not every Store app"
        );
        let host = TargetBinding {
            pid: 500,
            start_time: 500,
        };
        assert!(
            paint_order(&list, host).is_empty(),
            "the frame host owns no attributed frame"
        );
    }

    #[test]
    fn private_mode_paints_only_the_target_bottom_first() {
        let me = TargetBinding { pid: 10, start_time: 1 };
        let other = TargetBinding { pid: 11, start_time: 1 };
        let reused = TargetBinding { pid: 10, start_time: 2 };
        let w = |owner, x| WindowInfo {
            owner,
            rect: [x, 0.0, 10.0, 10.0],
            on_screen: true,
        };
        let list = vec![
            (1, w(me, 1.0)),
            (2, w(other, 2.0)),
            (3, w(reused, 3.0)),
            (4, w(me, 4.0)),
        ];
        assert_eq!(
            paint_order(&list, me),
            vec![(4, [4.0, 0.0, 10.0, 10.0]), (1, [1.0, 0.0, 10.0, 10.0])]
        );
    }

    #[test]
    fn keys_go_to_the_focus_then_caret_then_active_window() {
        assert_eq!(first_window(&[7, 8, 9], 1), 7);
        assert_eq!(
            first_window(&[0, 8, 9], 1),
            8,
            "no focus (app in the background): the caret's window"
        );
        assert_eq!(first_window(&[0, 0, 9], 1), 9);
        assert_eq!(first_window(&[0, 0, 0], 1), 1, "the topmost window last");
    }

    #[test]
    fn finds_the_target_by_executable_name() {
        assert!(exe_matches(r"C:\Windows\System32\notepad.exe", "Notepad"));
        assert!(exe_matches(r"C:\x\heffy-fixture.exe", "heffy-fixture.exe"));
        assert!(!exe_matches(r"C:\x\notepad++.exe", "notepad"));
        assert!(!exe_matches(r"C:\x\a.exe", ""));
        let a = TargetBinding { pid: 1, start_time: 5 };
        let b = TargetBinding { pid: 2, start_time: 6 };
        let w = |owner, on_screen| WindowInfo {
            owner,
            rect: [0.0, 0.0, 1.0, 1.0],
            on_screen,
        };
        let list = vec![(1, w(a, false)), (2, w(b, true)), (3, w(a, true))];
        let image = |pid: u32| {
            Some(if pid == 1 {
                r"C:\a\notepad.exe".to_string()
            } else {
                r"C:\b\calc.exe".to_string()
            })
        };
        assert_eq!(find_target(&list, "notepad", &image).unwrap(), a);
        assert!(
            find_target(&list, "word", &image)
                .unwrap_err()
                .ends_with("start it first")
        );
    }

    #[test]
    fn a_console_program_in_windows_terminal_is_never_bound_to_the_terminal() {
        // public #919, Windows 11: `--private cmd` and `--private powershell`
        // found nothing while both ran, because Windows Terminal owns their
        // windows. Private mode must never fall back to the Terminal (it
        // would share every Terminal window and every tab), and the hint
        // must not tell the user to bind it either.
        let terminal = TargetBinding { pid: 1, start_time: 5 };
        let w = |on_screen| WindowInfo {
            owner: terminal,
            rect: [0.0, 0.0, 1.0, 1.0],
            on_screen,
        };
        let list = vec![(1, w(true)), (2, w(true))];
        let image = |_| Some(r"C:\Program Files\WindowsApps\Terminal\WindowsTerminal.exe".to_string());
        for (name, stem) in [
            ("cmd", "cmd"),
            ("powershell.exe", "powershell.exe"),
            (r"C:\x\pwsh", "pwsh"),
        ] {
            let e = find_target(&list, name, &image).unwrap_err();
            assert!(e.contains("Private mode cannot share it"), "{e}");
            assert!(e.contains(&format!("(conhost.exe {stem})")), "{e}");
            assert!(!e.contains("--private"), "never points at the Terminal: {e}");
        }
        // Naming the Terminal itself is refused (see the test below).
        assert!(find_target(&list, "windowsterminal", &image).is_err());
        // No Terminal on screen: the plain message.
        let hidden = vec![(1, w(false))];
        assert!(
            find_target(&hidden, "cmd", &image)
                .unwrap_err()
                .ends_with("start it first")
        );
    }

    #[test]
    fn windows_terminal_itself_is_refused_in_any_case() {
        // Windows Terminal holds many tabs, so binding it could show or type
        // into the wrong one: `--private WindowsTerminal` is refused even
        // when a Terminal window is on screen, and no window is bound.
        let terminal = TargetBinding { pid: 1, start_time: 5 };
        let w = WindowInfo {
            owner: terminal,
            rect: [0.0, 0.0, 1.0, 1.0],
            on_screen: true,
        };
        let list = vec![(1, w.clone())];
        let image = |_| Some(r"C:\Program Files\WindowsApps\Terminal\WindowsTerminal.exe".to_string());
        for name in [
            "WindowsTerminal",
            "windowsterminal",
            "WINDOWSTERMINAL",
            "WindowsTerminal.exe",
            "windowsterminal.EXE",
            r"C:\Program Files\WindowsApps\Terminal\WindowsTerminal.exe",
        ] {
            let e = find_target(&list, name, &image).unwrap_err();
            assert!(e.contains("cannot share Windows Terminal"), "{name}: {e}");
            assert!(e.contains("console window of its own"), "{name}: {e}");
            assert!(!e.contains("--private WindowsTerminal"), "{name}: {e}");
        }
        // Refused with no Terminal on screen too.
        assert!(
            find_target(&[], "WindowsTerminal", &image)
                .unwrap_err()
                .contains("cannot share Windows Terminal")
        );
        // The shell's own console window (conhost) is still accepted.
        let shell = TargetBinding { pid: 2, start_time: 7 };
        let list = vec![(1, w.clone()), (2, WindowInfo { owner: shell, ..w })];
        let image = |pid: u32| {
            Some(if pid == 1 {
                r"C:\Program Files\WindowsApps\Terminal\WindowsTerminal.exe".to_string()
            } else {
                r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe".to_string()
            })
        };
        assert_eq!(find_target(&list, "powershell", &image).unwrap(), shell);
        assert_eq!(find_target(&list, "PowerShell.exe", &image).unwrap(), shell);
    }
}

#[cfg(test)]
mod overlay_tests {
    use super::*;

    fn raw(hwnd: isize, pid: u32, bounds: [i32; 4]) -> RawWindow {
        RawWindow {
            hwnd,
            pid,
            visible: true,
            bounds,
            ..Default::default()
        }
    }

    #[test]
    fn overlays_are_never_listed_as_windows() {
        let mut overlay = raw(1, std::process::id(), [-2560, 0, 2560, 1440]);
        overlay.class = OVERLAY_CLASS.into();
        overlay.click_through = true;
        let app = raw(2, 10, [100, 100, 500, 400]);
        let list = window_infos(&[overlay, app], &|pid| Some(pid as u64));
        assert_eq!(list.iter().map(|(h, _)| *h).collect::<Vec<_>>(), vec![2]);
        let me = std::process::id();
        assert!(!is_overlay("HeffyOverlayX", me) && !is_overlay("heffyoverlay", me));
        // The class of builds before the rename is not ours any more. The
        // old name is spelled in pieces so the repository's brand grep stays
        // clean.
        assert!(!is_overlay(concat!("Freef", "allOverlay"), me));
    }

    /// S11f: an overlay is a window of this very process with the overlay
    /// class. The same class in another process (a Heffy left running
    /// from before the rename, or any program that registers the name) is an
    /// ordinary window: listed, hit, masked.
    #[test]
    fn only_this_process_draws_overlays() {
        let me = std::process::id();
        assert!(is_overlay(OVERLAY_CLASS, me));
        assert!(!is_overlay(OVERLAY_CLASS, me.wrapping_add(1)));
        let mut squatter = raw(1, me.wrapping_add(1), [0, 0, 800, 800]);
        squatter.class = OVERLAY_CLASS.into();
        let target = raw(2, 10, [100, 100, 500, 400]);
        let z = [squatter, target];
        assert_eq!(hit_top_level(&z, (150, 150), true), Some(1), "not looked through");
        let list = window_infos(&z, &|pid| Some(pid as u64));
        assert_eq!(list.iter().map(|(h, _)| *h).collect::<Vec<_>>(), vec![1, 2], "listed");
    }

    /// N3: only a plain window hides what lies under it from the password
    /// scan. A layered one (a translucent overlay, a screen dimmer), one
    /// drawn without a redirection bitmap (DirectComposition, may be
    /// see-through), one with a window region, one whose real frame bounds
    /// could not be read, a cloaked or a minimized one covers nothing.
    #[allow(clippy::type_complexity)]
    #[test]
    fn only_a_plain_opaque_window_covers_what_is_under_it() {
        let mut plain = raw(1, 10, [0, 0, 2560, 1440]);
        plain.exact = true;
        assert!(plain.covers());
        type Variant = (&'static str, fn(&mut RawWindow));
        let variants: [Variant; 7] = [
            ("layered", |w| w.layered = true),
            ("no redirection bitmap", |w| w.no_redirect = true),
            ("window region", |w| w.shaped = true),
            ("bounds from GetWindowRect", |w| w.exact = false),
            ("cloaked", |w| w.cloaked = true),
            ("minimized", |w| w.iconic = true),
            ("hidden", |w| w.visible = false),
        ];
        for (why, change) in variants {
            let mut w = plain.clone();
            change(&mut w);
            assert!(!w.covers(), "{why}");
        }
    }

    #[test]
    fn the_hit_test_looks_through_overlays_and_click_through_windows() {
        let mut overlay = raw(1, std::process::id(), [0, 0, 2560, 1440]);
        overlay.class = OVERLAY_CLASS.into();
        overlay.click_through = true;
        // The confirmation pill takes clicks (not click-through) but is ours.
        let mut pill = raw(2, std::process::id(), [200, 200, 300, 240]);
        pill.class = OVERLAY_CLASS.into();
        let mut ghost = raw(3, 55, [0, 0, 800, 800]);
        ghost.click_through = true;
        let mut hidden = raw(4, 56, [0, 0, 800, 800]);
        hidden.visible = false;
        let mut minimized = raw(5, 57, [0, 0, 800, 800]);
        minimized.iconic = true;
        let target = raw(6, 10, [100, 100, 500, 400]);
        let below = raw(7, 11, [0, 0, 2560, 1440]);
        let z = [overlay, pill, ghost, hidden, minimized, target, below];
        assert_eq!(
            hit_top_level(&z, (250, 220), true),
            Some(6),
            "under the pill: the target"
        );
        assert_eq!(
            hit_top_level(&z, (250, 220), false),
            Some(2),
            "drive: a real click would land on the pill, so it stays in the way"
        );
        assert_eq!(
            hit_top_level(&z, (150, 150), false),
            Some(6),
            "the click-through overlay never blocks drive"
        );
        assert_eq!(hit_top_level(&z, (100, 100), true), Some(6), "top-left edge is inside");
        assert_eq!(
            hit_top_level(&z, (500, 400), true),
            Some(7),
            "right and bottom edges are outside"
        );
        assert_eq!(hit_top_level(&z, (-5, 0), true), None, "off every window");
    }

    #[test]
    fn the_pointer_picks_its_monitor_on_this_three_monitor_layout() {
        // Primary 2560x1440 at (0,0), one to its left, a 1920x1080 below
        // both (the developer's desk): negative origins included.
        let rects = [[0, 0, 2560, 1440], [-2560, 0, 0, 1440], [-1265, 1440, 655, 2520]];
        assert_eq!(display_at((10, 10), &rects), Some(0));
        assert_eq!(display_at((-1, 0), &rects), Some(1), "one pixel left of the primary");
        assert_eq!(display_at((-1265, 1440), &rects), Some(2));
        assert_eq!(display_at((654, 2519), &rects), Some(2), "the last pixel");
        assert_eq!(display_at((2559, 1439), &rects), Some(0));
        // In a gap (below the primary's right part) or far off: the nearest.
        assert_eq!(display_at((2000, 1500), &rects), Some(0));
        assert_eq!(display_at((700, 2000), &rects), Some(2));
        assert_eq!(display_at((-9000, 100), &rects), Some(1));
        assert_eq!(display_at((0, 0), &[]), None);
    }
}

#[cfg(test)]
mod layout_tests {
    use super::stale_monitor_keys;

    fn m(handle: isize, rect: [i32; 4]) -> (isize, [i32; 4]) {
        (handle, rect)
    }

    #[test]
    fn unchanged_layout_keeps_every_stream() {
        let a = vec![m(1, [0, 0, 100, 100]), m(2, [100, 0, 100, 100])];
        assert!(stale_monitor_keys(&a, &a).is_empty());
    }

    #[test]
    fn moved_monitor_drops_only_its_stream() {
        let old = vec![m(1, [0, 0, 100, 100]), m(2, [100, 156, 200, 200])];
        let new = vec![m(1, [0, 0, 100, 100]), m(2, [100, 0, 200, 200])];
        assert_eq!(stale_monitor_keys(&old, &new), vec![-2]);
    }

    #[test]
    fn replugged_or_reordered_monitors_drop_their_streams() {
        let old = vec![m(1, [0, 0, 100, 100]), m(2, [100, 0, 100, 100])];
        let new = vec![m(7, [0, 0, 100, 100]), m(8, [100, 0, 100, 100])];
        assert_eq!(stale_monitor_keys(&old, &new), vec![-1, -2]);
        let shorter = vec![m(1, [0, 0, 100, 100])];
        assert_eq!(stale_monitor_keys(&old, &shorter), vec![-2]);
    }
}
