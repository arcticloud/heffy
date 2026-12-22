//! `open` and the focused element on a real Windows desktop.
//!
//! Dry-run resolution always runs: it reads the Start menu, App Paths and
//! the known folders, and launches nothing. Everything that shows a window
//! (the fixture, a Drive launch through a shortcut the test makes in its own
//! folder) runs only with HEFFY_WINDOWS_E2E=1, like the other end-to-end
//! tests, and touches only processes the test started.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use heffy_client_core::backend::SECURE_ROLE;
use heffy_client_core::open::{self as core_open, OpenKind, OpenOutcome, OpenRequest};
use heffy_client_core::privacy::TargetBinding;
use heffy_client_core::protocol::Mode;
use heffy_windows::win::open::{self, OpenConfig};
use heffy_windows::{win, winlist};
use windows::Win32::Foundation::HWND;

const SECRET: &str = "fixture-secret-7f3a";

fn enabled() -> bool {
    if std::env::var("HEFFY_WINDOWS_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: set HEFFY_WINDOWS_E2E=1 (shows the fixture window)");
        return false;
    }
    true
}

fn ask(cfg: &OpenConfig, text: &str, mode: Mode, target: Option<(TargetBinding, &str)>) -> Result<OpenOutcome, String> {
    let link = core_open::link(text).map_err(str::to_string)?;
    open::open(
        cfg,
        &OpenRequest {
            text,
            link: link.as_ref(),
            mode,
            target,
            launch: false,
        },
    )
}

fn pids_of(exe: &str) -> Vec<u32> {
    let mut pids: Vec<u32> = win::probe::windows()
        .into_iter()
        .map(|(_, w)| w.owner.pid)
        .filter(|pid| win::probe::image_path(*pid).is_some_and(|p| winlist::exe_matches(&p, exe)))
        .collect();
    pids.sort_unstable();
    pids.dedup();
    pids
}

#[test]
fn dry_run_resolves_apps_links_and_folders_without_launching() {
    let cfg = OpenConfig::system();
    let before = pids_of("notepad");
    let r = ask(&cfg, "notepad", Mode::DryRun, None).unwrap();
    assert_eq!((r.kind, r.via, r.opened_app), (OpenKind::App, "dry-run", None));
    let r = ask(&cfg, "https://example.com", Mode::DryRun, None).unwrap();
    assert_eq!((r.kind, r.via), (OpenKind::Url, "dry-run"));
    let r = ask(&cfg, "mailto:someone@example.com", Mode::DryRun, None).unwrap();
    assert_eq!(r.kind, OpenKind::Draft);
    let r = ask(&cfg, "Downloads", Mode::DryRun, None).unwrap();
    assert_eq!(r.kind, OpenKind::Folder);
    assert_eq!(ask(&cfg, "calculator", Mode::DryRun, None).unwrap().kind, OpenKind::App);
    for nothing in ["zzqx no such app 9137", r"\\server\share", r"C:\Windows\notepad.exe"] {
        let e = ask(&cfg, nothing, Mode::DryRun, None).unwrap_err();
        assert!(e.starts_with("open_not_found"), "{nothing}: {e}");
    }
    let e = ask(&cfg, "file:///C:/Windows", Mode::DryRun, None).unwrap_err();
    assert!(e.starts_with("open_scheme_refused"), "{e}");
    // Nothing started.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(pids_of("notepad"), before);
}

struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn fixture() -> (Proc, TargetBinding) {
    let mut child = Proc(
        Command::new(env!("CARGO_BIN_EXE_heffy-fixture"))
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the fixture"),
    );
    let pid = child.0.id();
    let out = child.0.stdout.take().unwrap();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for _ in std::io::BufReader::new(out).lines() {}
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(start_time) = win::probe::start_time(pid) {
            let t = TargetBinding { pid, start_time };
            if top_window(t).is_some() {
                return (child, t);
            }
        }
        assert!(Instant::now() < deadline, "no fixture window");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn top_window(target: TargetBinding) -> Option<HWND> {
    winlist::paint_order(&win::probe::windows(), target)
        .last()
        .map(|(h, _)| win::probe::hwnd(*h))
}

/// Test setup only: focus one of the fixture's own controls through UI
/// Automation (it brings the fixture forward).
fn focus_control(window: HWND, id: i32) {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
    use windows::Win32::UI::WindowsAndMessaging::GetDlgItem;
    // SAFETY: UIA client calls on this thread (COM initialized by win::init),
    // on a child of the test's own window.
    unsafe {
        let child = GetDlgItem(Some(window), id).unwrap();
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        uia.ElementFromHandle(child).unwrap().SetFocus().unwrap();
    }
    std::thread::sleep(Duration::from_millis(300));
}

#[test]
fn the_focused_field_is_reported_and_a_password_never_shows_its_value() {
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let (_fx, target) = fixture();
    let window = top_window(target).unwrap();
    let mut ax = win::backends(Some(target), false).unwrap().ax;

    focus_control(window, 1);
    let f = ax.focused(Some(target)).expect("the Name field has focus");
    eprintln!("name field: {f:?}");
    assert_eq!((f.role.as_str(), f.title.as_str()), ("field", "Name"));
    // Without a target: the app in front, which is the fixture.
    let f = ax.focused(None).expect("the app in front");
    assert_eq!(f.role, "field");

    focus_control(window, 2);
    let f = ax.focused(Some(target)).expect("the Password field has focus");
    eprintln!("password field: {f:?}");
    assert_eq!(f.role, SECURE_ROLE);
    assert!(!format!("{f:?}").contains(SECRET), "{f:?}");

    focus_control(window, 3);
    let f = ax.focused(Some(target)).expect("the button has focus");
    assert_eq!((f.role.as_str(), f.title.as_str()), ("button", "Press me"));

    // Another app's focus is never reported for a session bound elsewhere.
    let me = std::process::id();
    let other = TargetBinding {
        pid: me,
        start_time: win::probe::start_time(me).unwrap(),
    };
    assert!(ax.focused(Some(other)).is_none());
}

#[test]
fn with_a_target_open_stays_on_it() {
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let (_fx, target) = fixture();
    let cfg = OpenConfig::system();
    let bound = Some((target, "heffy-fixture"));
    for mode in [Mode::DryRun, Mode::Background] {
        let r = ask(&cfg, "heffy-fixture", mode, bound).unwrap();
        assert_eq!((r.kind, r.opened_app), (OpenKind::App, None), "{mode:?}");
        for elsewhere in ["notepad", "Downloads", "https://example.com", "mailto:a@example.com"] {
            let e = ask(&cfg, elsewhere, mode, bound).unwrap_err();
            assert!(e.starts_with("off_target_app"), "{elsewhere} {mode:?}: {e}");
        }
    }
    // Drive brings the bound instance forward and names it.
    let r = ask(&cfg, "heffy-fixture", Mode::Drive, bound).unwrap();
    assert_eq!(r.opened_app.as_deref(), Some("heffy-fixture"));
    assert_eq!(pids_of("heffy-fixture"), vec![target.pid], "no second instance");
}

#[test]
fn drive_open_brings_the_requested_window_forward() {
    if !enabled() {
        return;
    }
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOTOWNER, GetAncestor, GetForegroundWindow};

    win::init().unwrap();
    let (_requested, target) = fixture();
    let (_other, other) = fixture();
    let target_window = top_window(target).unwrap();
    let other_window = top_window(other).unwrap();
    let foreground = || {
        // SAFETY: read-only queries of the current foreground window.
        unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) }
    };
    focus_control(other_window, 1);
    assert_eq!(foreground(), other_window, "the requested fixture starts behind");

    let cfg = OpenConfig::system();
    let bound = Some((target, "heffy-fixture"));
    let background = ask(&cfg, "heffy-fixture", Mode::Background, bound).unwrap();
    assert_eq!(background.opened_app, None);
    assert_eq!(foreground(), other_window, "Background leaves focus alone");

    let result = ask(&cfg, "heffy-fixture", Mode::Drive, bound).unwrap();
    let front = foreground();
    assert_eq!(result.opened_app.as_deref(), Some("heffy-fixture"));
    assert!(front == target_window || win::probe::pid_of(front) == target.pid);
}

/// Writes `<dir>\<name>.lnk` pointing at `exe`.
fn shortcut(dir: &Path, name: &str, exe: &Path) -> PathBuf {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface};
    let lnk = dir.join(format!("{name}.lnk"));
    // SAFETY: COM calls on this thread (initialized by win::init).
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(&HSTRING::from(exe.as_os_str())).unwrap();
        link.cast::<IPersistFile>()
            .unwrap()
            .Save(&HSTRING::from(lnk.as_os_str()), true)
            .unwrap();
    }
    lnk
}

#[test]
fn drive_opens_an_app_from_a_start_menu_folder() {
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let dir = PathBuf::from(format!(r"C:\tmp\ff-i\startmenu-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("Tools")).unwrap();
    shortcut(
        &dir.join("Tools"),
        "Heffy Fixture",
        Path::new(env!("CARGO_BIN_EXE_heffy-fixture")),
    );
    let cfg = OpenConfig::only(vec![dir.clone()]);
    let before = pids_of("heffy-fixture");

    let dry = ask(&cfg, "Heffy Fixture", Mode::DryRun, None).unwrap();
    assert_eq!((dry.kind, dry.opened_app.as_deref()), (OpenKind::App, None));
    assert_eq!(pids_of("heffy-fixture"), before, "dry-run launches nothing");

    let r = ask(&cfg, "heffy fixture", Mode::Drive, None);
    let launched: Vec<u32> = pids_of("heffy-fixture")
        .into_iter()
        .filter(|p| !before.contains(p))
        .collect();
    for pid in &launched {
        let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/F"]).output();
    }
    let _ = std::fs::remove_dir_all(&dir);
    let r = r.unwrap();
    eprintln!("opened: {r:?}, new pids {launched:?}");
    assert_eq!((r.kind, r.via), (OpenKind::App, "shell"));
    assert_eq!(r.opened_app.as_deref(), Some("heffy-fixture"));
    assert_eq!(launched.len(), 1, "one new instance");
}
