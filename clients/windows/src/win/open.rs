//! `open "..."` through the Windows shell. The rules are in
//! [`crate::open`]; this reads the Start menu (shell:AppsFolder and the
//! Start Menu Programs shortcuts), App Paths and the window list, launches
//! with ShellExecuteEx or the Store app activation manager, and brings the
//! opened window forward in Drive. It posts no input events.
//!
//! - Dry-run resolves the name and launches nothing, except in the launch
//!   step (`OpenRequest::launch`, no target): the person picked Background
//!   but no app yet, and their own `open` launches an installed app by its
//!   name, a home folder or an http or https link, as the Start menu would,
//!   and nothing else (`launch_only`).
//! - Background has a bound target (the session refuses it otherwise): the
//!   target is already where keys go, so opening it does nothing, and a web
//!   link is refused (`background_focus`): a browser brings itself forward.
//! - Drive with a target brings the bound instance forward (never a second
//!   instance), or opens a web link in it when it is a browser.
//! - Drive on the full screen switches to the app when it has a window
//!   (File Explorer always opens a new one), else launches it, waits up to
//!   a few seconds for its window and brings that forward. `opened_app` is
//!   the window's program description ("Google Chrome").
//!
//! All of it runs on a short-lived thread of its own with a single-threaded
//! COM apartment, as the shell expects.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use heffy_client_core::backend::OpenWork;
use heffy_client_core::open::{
    LAUNCH_REFUSED, Link, NOT_FOUND, OFF_TARGET, OpenKind, OpenOutcome, OpenRequest, launch_name,
};
use heffy_client_core::privacy::TargetBinding;
use heffy_client_core::protocol::Mode;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, STGM_READ,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId, GetProcessId};
use windows::Win32::UI::Shell::{
    AO_NONE, ApplicationActivationManager, BHID_EnumItems, FOLDERID_AppsFolder, FOLDERID_CommonPrograms,
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile,
    FOLDERID_Programs, FOLDERID_Videos, IApplicationActivationManager, IEnumShellItems, IShellItem, IShellLinkW,
    KF_FLAG_DEFAULT, SEE_MASK_CLASSNAME, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
    SHELLEXECUTEINFOW, SHGetKnownFolderItem, SHGetKnownFolderPath, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    SLGP_RAWPATH, ShellExecuteExW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, GA_ROOTOWNER, GetAncestor, GetForegroundWindow,
    GetWindowThreadProcessId, IsHungAppWindow, IsIconic, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow,
    ShowWindow, ShowWindowAsync,
};
use windows::core::{GUID, Interface, PCWSTR, PWSTR};

use super::probe;
use crate::open::{self as rules, AppEntry, HomeFolder, Launch, Resolved, in_block};
use crate::winlist;

/// Where `open` looks for apps.
#[derive(Debug, Clone)]
pub struct OpenConfig {
    /// Folders of Start menu shortcuts (.lnk), searched by file name.
    pub start_dirs: Vec<PathBuf>,
    /// The Start menu's app list (shell:AppsFolder): Store and desktop apps
    /// by the names the Start menu shows.
    pub apps_folder: bool,
    /// App Paths in the registry (`chrome` is chrome.exe).
    pub app_paths: bool,
    /// How long Drive waits for a launched app's window.
    pub window_wait: Duration,
}

impl OpenConfig {
    /// This user's Start menu, all users' Start menu and App Paths.
    pub fn system() -> OpenConfig {
        let start_dirs = [FOLDERID_Programs, FOLDERID_CommonPrograms]
            .iter()
            .filter_map(known_path)
            .map(PathBuf::from)
            .collect();
        OpenConfig {
            start_dirs,
            apps_folder: true,
            app_paths: true,
            window_wait: Duration::from_secs(4),
        }
    }

    /// Only the shortcuts in `dirs` and Windows' well-known apps: tests point
    /// it at a folder of their own.
    pub fn only(dirs: Vec<PathBuf>) -> OpenConfig {
        OpenConfig {
            start_dirs: dirs,
            apps_folder: false,
            app_paths: false,
            window_wait: Duration::from_secs(10),
        }
    }
}

struct Index {
    entries: Arc<Vec<AppEntry>>,
    built: Instant,
    dirs: Vec<PathBuf>,
    apps_folder: bool,
    // Non-program links are excluded from matching, but their targets
    // still matter when checking a desktop AppsFolder item.
    excluded_links: Vec<AppEntry>,
}

static INDEX: Mutex<Option<Index>> = Mutex::new(None);

#[cfg(test)]
std::thread_local! {
    static INDEX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn cached_entries(index: &mut Option<Index>, cfg: &OpenConfig, age: Duration) -> Arc<Vec<AppEntry>> {
    if let Some(i) = index
        && i.dirs == cfg.start_dirs
        && i.apps_folder == cfg.apps_folder
        && i.built.elapsed() < age
    {
        return Arc::clone(&i.entries);
    }
    #[cfg(test)]
    INDEX_BUILDS.with(|n| n.set(n.get() + 1));
    let mut entries = Vec::new();
    let mut excluded_links = Vec::new();
    if cfg.apps_folder {
        entries.extend(apps_folder_entries());
    }
    for dir in &cfg.start_dirs {
        shortcut_entries(dir, 0, &mut entries, &mut excluded_links);
    }
    let entries = Arc::new(entries);
    *index = Some(Index {
        entries: Arc::clone(&entries),
        built: Instant::now(),
        dirs: cfg.start_dirs.clone(),
        apps_folder: cfg.apps_folder,
        excluded_links,
    });
    entries
}

fn entries(cfg: &OpenConfig) -> Arc<Vec<AppEntry>> {
    let mut index = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    cached_entries(&mut index, cfg, Duration::from_secs(600))
}

fn cached_match(index: &mut Option<Index>, cfg: &OpenConfig, text: &str) -> Option<AppEntry> {
    let list = cached_entries(index, cfg, Duration::from_secs(600));
    if let Some(entry) = rules::best_match(text, &list) {
        return Some(entry.clone());
    }
    let refreshed = cached_entries(index, cfg, Duration::from_secs(5));
    if Arc::ptr_eq(&list, &refreshed) {
        return None;
    }
    rules::best_match(text, &refreshed).cloned()
}

#[test]
fn cache_hit_does_not_reenumerate() {
    let cfg = OpenConfig::only(Vec::new());
    let mut index = None;
    INDEX_BUILDS.with(|n| n.set(0));
    cached_entries(&mut index, &cfg, Duration::from_secs(600));
    let entry = rules::apps_folder_entry("Test editor", "Test.Editor", &|_| None).unwrap();
    Arc::make_mut(&mut index.as_mut().unwrap().entries).push(entry.clone());
    assert_eq!(cached_match(&mut index, &cfg, "Test editor"), Some(entry));
    INDEX_BUILDS.with(|n| assert_eq!(n.get(), 1));
}

#[test]
fn cache_miss_rebuilds_once_after_five_seconds() {
    let dir = std::env::temp_dir().join(format!("heffy-open-index-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let cfg = OpenConfig::only(vec![dir.clone()]);
    let mut index = None;
    INDEX_BUILDS.with(|n| n.set(0));
    assert!(cached_match(&mut index, &cfg, "Test editor").is_none());
    INDEX_BUILDS.with(|n| assert_eq!(n.get(), 1));
    // An unresolved shortcut can still be matched by its display name.
    let link = dir.join("Test editor.lnk");
    std::fs::write(&link, []).unwrap();
    assert!(cached_match(&mut index, &cfg, "Test editor").is_none());
    index.as_mut().unwrap().built = Instant::now() - Duration::from_secs(6);
    let matched = cached_match(&mut index, &cfg, "Test editor");
    std::fs::remove_file(&link).unwrap();
    std::fs::remove_dir(&dir).unwrap();
    assert_eq!(matched.unwrap().name, "Test editor");
    INDEX_BUILDS.with(|n| assert_eq!(n.get(), 2));
    assert!(cached_match(&mut index, &cfg, "Zz No Such App").is_none());
    INDEX_BUILDS.with(|n| assert_eq!(n.get(), 2));
}

#[test]
fn cache_is_keyed_by_start_menu_dirs() {
    let first_cfg = OpenConfig::only(Vec::new());
    let other_cfg = OpenConfig::only(vec![std::env::temp_dir().join("heffy-nonexistent-start-menu")]);
    let mut index = None;
    INDEX_BUILDS.with(|n| n.set(0));
    let first = cached_entries(&mut index, &first_cfg, Duration::from_secs(600));
    let other = cached_entries(&mut index, &other_cfg, Duration::from_secs(600));
    assert!(!Arc::ptr_eq(&first, &other));
    INDEX_BUILDS.with(|n| assert_eq!(n.get(), 2));
}

#[test]
fn a_cached_app_that_moved_is_found_again() {
    let dir = std::env::temp_dir().join(format!("heffy-open-moved-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let exe = dir.join("editor.exe");
    std::fs::write(&exe, []).unwrap();
    // SAFETY: COM on this test thread; the shell link is released before the
    // thread ends.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(PCWSTR(wide(exe.to_str().unwrap()).as_ptr())).unwrap();
        let file = wide(dir.join("Test editor.lnk").to_str().unwrap());
        link.cast::<IPersistFile>()
            .unwrap()
            .Save(PCWSTR(file.as_ptr()), true)
            .unwrap();
    }
    let cfg = OpenConfig::only(vec![dir.clone()]);
    let index = Mutex::new(None);
    cached_entries(&mut index.lock().unwrap(), &cfg, Duration::from_secs(600));
    // What the index held before the program moved.
    let old = dir.join("old.exe").to_str().unwrap().to_string();
    Arc::make_mut(&mut index.lock().unwrap().as_mut().unwrap().entries)[0] = AppEntry {
        name: "Test editor".into(),
        launch: Launch::Shell(old.clone()),
        exe: Some(old),
        package: None,
        fresh: false,
    };
    INDEX_BUILDS.with(|n| n.set(0));
    let found = resolve_launch_in(&index, &cfg, "Test editor");
    // Gone for good: one more build, then the refusal (no loop).
    std::fs::remove_file(&exe).unwrap();
    let gone = resolve_launch_in(&index, &cfg, "Test editor");
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(found.unwrap().exe.unwrap().ends_with("editor.exe"));
    assert_eq!(gone, Err(NOT_FOUND.to_string()));
    INDEX_BUILDS.with(|n| assert_eq!(n.get(), 2));
}

/// Warm the Start menu index without blocking backend creation.
pub fn warm(cfg: OpenConfig) {
    let _ = std::thread::Builder::new()
        .name("heffy-open-warm".into())
        .spawn(move || {
            // SAFETY: COM for this thread only, undone before it ends.
            let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
            if com {
                entries(&cfg);
                // SAFETY: pairs the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
        });
}

/// The request, owned, for the shell thread.
struct Job {
    text: String,
    link: Option<Link>,
    mode: Mode,
    target: Option<(TargetBinding, String)>,
}

/// [`start`], and wait for its answer.
pub fn open(cfg: &OpenConfig, req: &OpenRequest) -> Result<OpenOutcome, String> {
    start(cfg, req).wait()
}

/// `open` on a thread with a single-threaded COM apartment: the app takes
/// seconds to show its window, and the caller has more to do meanwhile.
pub fn start(cfg: &OpenConfig, req: &OpenRequest) -> OpenWork {
    let job = Job {
        text: req.text.to_string(),
        link: req.link.cloned(),
        mode: req.mode,
        target: req.target.map(|(b, n)| (b, n.to_string())),
    };
    let launch = req.launch;
    let cfg = cfg.clone();
    let (send, reply) = mpsc::channel();
    let started = std::thread::Builder::new().name("heffy-open".into()).spawn(move || {
        // SAFETY: COM for this thread only, undone before it ends.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
        let out = if launch {
            launch_only(&cfg, &job)
        } else {
            run(&cfg, &job)
        };
        if com {
            // SAFETY: pairs the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
        let _ = send.send(out);
    });
    match started {
        Ok(_) => OpenWork::new(reply),
        Err(e) => OpenWork::done(Err(format!("open_failed: {e}"))),
    }
}

/// Resolve only (dry-run, any thread): what `text` would open.
pub fn resolve_name(cfg: &OpenConfig, text: &str) -> Option<Resolved> {
    // SAFETY: initialize COM before a possible index build on this thread.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
    let resolved = resolve(cfg, text);
    if com {
        // SAFETY: pairs the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    resolved
}

fn done(kind: OpenKind, mode: Mode, opened_app: Option<String>) -> OpenOutcome {
    OpenOutcome {
        kind,
        via: if mode == Mode::DryRun { "dry-run" } else { "shell" },
        opened_app,
        exe: None,
    }
}

#[test]
fn private_open_requires_the_bound_process_instance() {
    let pid = std::process::id();
    let start_time = probe::start_time(pid).unwrap();
    let cfg = OpenConfig::only(Vec::new());
    let job = |time, mode| Job {
        text: "Shared app".into(),
        link: None,
        mode,
        target: Some((TargetBinding { pid, start_time: time }, "Shared app".into())),
    };
    for mode in [Mode::DryRun, Mode::Background] {
        assert!(run(&cfg, &job(start_time, mode)).is_ok());
        assert_eq!(run(&cfg, &job(start_time + 1, mode)).unwrap_err(), OFF_TARGET);
    }
}

/// The launch step's own checks, none of which starts anything: a target,
/// a mail draft, a path, a file name or an argument is refused before any
/// lookup, and an unknown name is not found (no Start menu, no App Paths).
#[test]
fn the_launch_step_refuses_before_it_looks_anything_up() {
    let cfg = OpenConfig::only(Vec::new());
    let job = |text: &str, link: Option<Link>, target: Option<(TargetBinding, String)>| Job {
        text: text.into(),
        link,
        mode: Mode::DryRun,
        target,
    };
    let me = TargetBinding {
        pid: std::process::id(),
        start_time: probe::start_time(std::process::id()).unwrap(),
    };
    assert_eq!(
        launch_only(&cfg, &job("Notepad", None, Some((me, "x".into())))).unwrap_err(),
        OFF_TARGET
    );
    let mail = Link {
        url: "mailto:a@example.org".into(),
        mailto: true,
    };
    assert_eq!(
        launch_only(&cfg, &job("mailto:a@example.org", Some(mail), None)).unwrap_err(),
        LAUNCH_REFUSED
    );
    for bad in [
        "notepad.exe",
        "C:\\Windows\\System32\\notepad.exe",
        "\\\\server\\share\\tool.exe",
        "setup.lnk",
        "run.bat",
        "~",
        "notepad C:\\secret.txt",
        "cmd /c whoami",
        "ms-settings:",
        "ms-settings:sound",
        "ms-settings:privacy-microphone",
        "shell:RecycleBinFolder",
        "shell:AppsFolder",
    ] {
        assert_eq!(
            launch_only(&cfg, &job(bad, None, None)).unwrap_err(),
            LAUNCH_REFUSED,
            "{bad}"
        );
    }
    assert_eq!(
        launch_only(&cfg, &job("Zz No Such App", None, None)).unwrap_err(),
        NOT_FOUND
    );
}

#[test]
fn only_fixed_builtin_names_authorize_system_uris() {
    use heffy_client_core::open::{launch_matches, link};

    let cfg = OpenConfig::only(Vec::new());
    let index = Mutex::new(None);
    for (name, uri) in [
        ("Settings", "ms-settings:"),
        ("Sound settings", "ms-settings:sound"),
        ("settings camera privacy", "ms-settings:privacy-webcam"),
        ("Recycle Bin", "shell:RecycleBinFolder"),
    ] {
        let entry = resolve_launch_in(&index, &cfg, name).unwrap();
        assert_eq!(entry.launch, Launch::Shell(uri.into()));
        assert!(link(uri).is_err());
        for other in ["Unrelated app", uri] {
            assert_eq!(
                check_launch_entry(&index, &cfg, other, entry.clone()),
                Err(LAUNCH_REFUSED.into()),
            );
        }
        for other in [
            "ms-settings:unknown",
            "ms-settings:sound?other=value",
            "shell:AppsFolder",
        ] {
            let forged = AppEntry {
                launch: Launch::Shell(other.into()),
                ..entry.clone()
            };
            assert_eq!(
                check_launch_entry(&index, &cfg, name, forged),
                Err(LAUNCH_REFUSED.into())
            );
        }
    }
    for (request, name) in [
        ("open Sound settings", "Sound settings"),
        ("open time in settings", "time in settings"),
        ("открой настройки звука", "Sound settings"),
        ("открой параметры wi-fi", "Wi-Fi settings"),
        ("открой корзину", "Recycle Bin"),
    ] {
        assert!(launch_matches(request, name), "{request}");
        assert!(resolve_launch_in(&index, &cfg, name).is_ok(), "{name}");
    }
}

fn run(cfg: &OpenConfig, job: &Job) -> Result<OpenOutcome, String> {
    if let Some((binding, _)) = &job.target
        && probe::start_time(binding.pid) != Some(binding.start_time)
    {
        return Err(OFF_TARGET.into());
    }
    if let Some(link) = &job.link {
        return open_link(link, job);
    }
    if let Some((binding, name)) = job.target.as_ref() {
        // Private mode: the target, or one and the same error for anything
        // else, installed or not (S11b).
        let image = probe::image_path(binding.pid);
        if probe::start_time(binding.pid) != Some(binding.start_time) {
            return Err(OFF_TARGET.into());
        }
        let named = rules::is_target(&job.text, None, name, image.as_deref(), None);
        let resolved = if named { None } else { resolve(cfg, &job.text) };
        let description = image.as_deref().and_then(file_description);
        let is_target =
            |e: &AppEntry| rules::is_target(&job.text, Some(e), name, image.as_deref(), description.as_deref());
        rules::private_open(named, resolved.as_ref(), &is_target)?;
        return match job.mode {
            Mode::DryRun | Mode::Background => Ok(done(OpenKind::App, job.mode, None)),
            _ => {
                // The bound instance, never a second one.
                let h = target_window(*binding).ok_or("open_failed: the target app has no window to bring forward")?;
                bring_forward(h);
                Ok(done(OpenKind::App, job.mode, Some(name.clone())))
            }
        };
    }
    let resolving = Instant::now();
    match resolve(cfg, &job.text).ok_or(NOT_FOUND)? {
        Resolved::Folder(path) => {
            // S14c: never Heffy's settings, history or logs.
            if crate::datadir::is_data_path(&path) {
                return Err(crate::datadir::REFUSED.into());
            }
            if job.mode != Mode::DryRun {
                shell_execute(&path, None, true)?;
            }
            Ok(done(OpenKind::Folder, job.mode, None))
        }
        Resolved::App(entry) => {
            if rules::is_heffy(&entry, &is_own_file) {
                return Err(rules::OWN_APP.into());
            }
            if job.mode == Mode::DryRun {
                return Ok(done(OpenKind::App, job.mode, None));
            }
            let (_, pid) = open_app_window(&entry, cfg.window_wait, resolving.elapsed())?;
            let opened = (pid != 0)
                .then(|| probe::image_path(pid))
                .flatten()
                .map(|image| file_description(&image).unwrap_or_else(|| rules::exe_stem(&image)))
                .or(Some(entry.name.clone()));
            Ok(done(OpenKind::App, job.mode, opened))
        }
    }
}

/// A web link or mail draft. With a target, only a web link, and only in a
/// target that is a browser (in Drive: a browser brings itself forward).
fn open_link(link: &Link, job: &Job) -> Result<OpenOutcome, String> {
    let kind = if link.mailto { OpenKind::Draft } else { OpenKind::Url };
    if let Some((binding, _)) = &job.target {
        let image = probe::image_path(binding.pid).ok_or(OFF_TARGET)?;
        if probe::start_time(binding.pid) != Some(binding.start_time) || link.mailto || !rules::is_browser(&image) {
            return Err(OFF_TARGET.into());
        }
        match job.mode {
            Mode::DryRun => return Ok(done(kind, job.mode, None)),
            Mode::Background => {
                return Err(
                    "background_focus: a browser comes forward when it opens a link, which Background \
                            mode never does; type the address in the browser, or use Drive mode"
                        .into(),
                );
            }
            _ => {}
        }
        let arg = rules::quoted_arg(&link.url).ok_or("open_invalid_url")?;
        shell_execute(&image, Some(&arg), false)?;
        if let Some(h) = target_window(*binding) {
            bring_forward(h);
        }
        return Ok(done(kind, job.mode, None));
    }
    if job.mode != Mode::DryRun {
        shell_execute(&link.url, None, false)?;
    }
    Ok(done(kind, job.mode, None))
}

/// The launch step (TASK-OPEN-APP): with no target and no app picked,
/// open for real only what the person asked by name, as the Start menu
/// would: an http or https link, a home folder, or an installed app (the
/// Start menu, Windows' own apps by name, App Paths). Never a path, a file,
/// a program or shortcut file name, an argument or a mail draft; the session
/// checked the same before this. Heffy itself and its data folders stay
/// refused as in Drive.
fn launch_only(cfg: &OpenConfig, job: &Job) -> Result<OpenOutcome, String> {
    let launched = |kind, opened_app, exe| OpenOutcome {
        kind,
        via: "shell",
        opened_app,
        exe,
    };
    if job.target.is_some() {
        return Err(OFF_TARGET.into());
    }
    if let Some(link) = &job.link {
        let url = link.url.to_ascii_lowercase();
        if link.mailto || !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(LAUNCH_REFUSED.into());
        }
        shell_execute(&link.url, None, false)?;
        return Ok(launched(OpenKind::Url, None, None));
    }
    if !launch_name(&job.text) {
        return Err(LAUNCH_REFUSED.into());
    }
    if let Some(f) = rules::home_folder(&job.text) {
        let path = home_folder(f).filter(|p| plain_dir(p)).ok_or(NOT_FOUND)?;
        if crate::datadir::is_data_path(&path) {
            return Err(crate::datadir::REFUSED.into());
        }
        shell_execute(&path, None, true)?;
        return Ok(launched(OpenKind::Folder, None, None));
    }
    let resolving = Instant::now();
    let entry = resolve_launch_app(cfg, &job.text)?;
    let (h, pid) = open_app_window(&entry, cfg.window_wait, resolving.elapsed())?;
    let image = (pid != 0).then(|| probe::image_path(pid)).flatten();
    let opened = image
        .as_deref()
        .map(|i| file_description(i).unwrap_or_else(|| rules::exe_stem(i)))
        .or(Some(entry.name.clone()));
    // Private mode picks an app by its program file (winlist::find_target).
    let exe = image.as_deref().filter(|_| h != 0).map(rules::exe_stem);
    Ok(launched(OpenKind::App, opened, exe))
}

/// Resolve the name before starting anything. Desktop app IDs come only
/// from the enumerated AppsFolder; a matching shortcut's known target is
/// checked even when its arguments require launching the shell item.
fn resolve_launch_app(cfg: &OpenConfig, text: &str) -> Result<AppEntry, String> {
    resolve_launch_in(&INDEX, cfg, text)
}

/// A cached entry whose program has moved since the index was built is not
/// the answer: the index is built again, once.
fn resolve_launch_in(index: &Mutex<Option<Index>>, cfg: &OpenConfig, text: &str) -> Result<AppEntry, String> {
    let entry = resolve_app(index, cfg, text).ok_or(NOT_FOUND)?;
    match check_launch_entry(index, cfg, text, entry.clone()) {
        Err(_) if program_gone(&entry) => {
            *index.lock().unwrap_or_else(|e| e.into_inner()) = None;
            check_launch_entry(index, cfg, text, resolve_app(index, cfg, text).ok_or(NOT_FOUND)?)
        }
        checked => checked,
    }
}

/// Is the shortcut of `entry`, or the program it names, no longer there?
/// Only drive paths are looked at, never a network one.
fn program_gone(entry: &AppEntry) -> bool {
    let program = match &entry.launch {
        Launch::Shell(file) if file.to_ascii_lowercase().ends_with(".lnk") => {
            if !Path::new(file).is_file() {
                return true;
            }
            shortcut_target(file)
        }
        Launch::Shell(file) => Some(file.clone()),
        Launch::AppsFolder(_) => entry.exe.clone(),
    };
    program.is_some_and(|p| rules::app_path_value(&p) && !Path::new(&p).is_file())
}

fn check_launch_entry(
    index: &Mutex<Option<Index>>,
    cfg: &OpenConfig,
    text: &str,
    mut entry: AppEntry,
) -> Result<AppEntry, String> {
    let builtin = rules::well_known(text, &super::system_dirs()).as_ref() == Some(&entry);
    if rules::is_heffy(&entry, &is_own_file) {
        return Err(rules::OWN_APP.into());
    }
    if let Launch::AppsFolder(id) = &entry.launch {
        if entry.package.as_ref() == Some(id)
            && id.split_once('!').is_some_and(|(family, app)| {
                !family.is_empty()
                    && !app.is_empty()
                    && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-!".contains(c))
                    && !app.contains('!')
            })
        {
            return Ok(entry);
        }
    }
    if builtin && matches!(&entry.launch, Launch::Shell(uri) if rules::builtin_open_uri(uri)) {
        return Ok(entry);
    }
    let path = match &entry.launch {
        Launch::Shell(path) if builtin => Some(path.clone()),
        _ => rules::launch_executable(&entry, &shortcut_details),
    };
    if let Some(path) = path {
        let real = checked_launch_path(&path, builtin)?;
        entry.exe = Some(real.clone());
        entry.launch = Launch::Shell(real);
        return Ok(entry);
    }
    if cfg.apps_folder && !builtin && matches!(&entry.launch, Launch::AppsFolder(_)) {
        let mut index = index.lock().unwrap_or_else(|e| e.into_inner());
        let list = cached_entries(&mut index, cfg, Duration::from_secs(600));
        let excluded = &index.as_ref().expect("index built").excluded_links;
        return resolve_desktop_id(entry, &list, excluded, &shortcut_details);
    }
    Err(LAUNCH_REFUSED.into())
}

fn resolve_desktop_id(
    mut entry: AppEntry,
    listed: &[AppEntry],
    excluded: &[AppEntry],
    shortcut: &dyn Fn(&str) -> Option<(String, String)>,
) -> Result<AppEntry, String> {
    let Launch::AppsFolder(id) = &entry.launch else {
        return Err(LAUNCH_REFUSED.into());
    };
    if id.is_empty()
        || matches!(id.as_str(), "." | "..")
        || id.contains(['\\', '/', ':', '!', '"', '<', '>', '*', '?', '|'])
        || id.chars().any(char::is_control)
        || !listed.iter().any(|e| e.launch == entry.launch && e.name == entry.name)
    {
        return Err(LAUNCH_REFUSED.into());
    }
    if let Some(path) = &entry.exe {
        checked_launch_path(path, false)?;
    }
    let name = rules::normalize(&entry.name);
    for link in listed.iter().chain(excluded) {
        if rules::normalize(&link.name) != name {
            continue;
        }
        if let Launch::Shell(file) = &link.launch
            && file.to_ascii_lowercase().ends_with(".lnk")
        {
            if rules::is_heffy(link, &is_own_file) {
                return Err(rules::OWN_APP.into());
            }
            if let Some((target, args)) = shortcut(file) {
                let real = checked_launch_path(&target, false)?;
                if args.trim().is_empty() {
                    entry.exe = Some(real);
                }
            } else if let Some(target) = &link.exe {
                checked_launch_path(target, false)?;
            }
        }
    }
    Ok(entry)
}

fn checked_launch_path(path: &str, builtin: bool) -> Result<String, String> {
    if !rules::app_path_value(path) || (!builtin && rules::launch_script_host(path)) {
        return Err(LAUNCH_REFUSED.into());
    }
    let real = std::fs::canonicalize(path).map_err(|_| NOT_FOUND.to_string())?;
    let real = real.to_str().ok_or(LAUNCH_REFUSED)?;
    let real = real.strip_prefix(r"\\?\").unwrap_or(real);
    if !rules::app_path_value(real) || !Path::new(real).is_file() || (!builtin && rules::launch_script_host(real)) {
        return Err(LAUNCH_REFUSED.into());
    }
    if is_own_file(real) {
        return Err(rules::OWN_APP.into());
    }
    if crate::datadir::is_data_path(real) {
        return Err(crate::datadir::REFUSED.into());
    }
    Ok(real.to_string())
}

#[test]
fn desktop_ids_are_listed_and_check_the_shortcut_target() {
    let entry = rules::apps_folder_entry("Test editor", "Test.Editor", &|_| None).unwrap();
    let shortcut = AppEntry {
        name: entry.name.clone(),
        launch: Launch::Shell(r"C:\Menu\Test editor.lnk".into()),
        exe: None,
        package: None,
        fresh: false,
    };
    let listed = [entry.clone(), shortcut];
    assert_eq!(
        resolve_desktop_id(entry.clone(), &[], &[], &|_| None),
        Err(LAUNCH_REFUSED.into())
    );
    for target in [r"C:\Windows\System32\cmd.exe", r"C:\Menu\readme.txt"] {
        assert_eq!(
            resolve_desktop_id(entry.clone(), &listed, &[], &|_| Some((target.into(), "args".into()))),
            Err(LAUNCH_REFUSED.into())
        );
    }
    let result = resolve_desktop_id(entry.clone(), &listed, &[], &|_| None).unwrap();
    assert_eq!(result.launch, entry.launch);

    let target = rules::well_known("notepad", &super::system_dirs()).unwrap();
    let Launch::Shell(path) = target.launch else {
        unreachable!()
    };
    let result = resolve_desktop_id(entry.clone(), &listed, &[], &|_| Some((path.clone(), "args".into()))).unwrap();
    assert_eq!(result.launch, entry.launch);
    assert!(result.exe.is_none());
}

fn resolve(cfg: &OpenConfig, text: &str) -> Option<Resolved> {
    let home = known_path(&FOLDERID_Profile).or_else(|| std::env::var("USERPROFILE").ok())?;
    if let Some(path) = rules::path_spec(text, &home) {
        // A path is a folder or nothing, never an app.
        return path.filter(|p| plain_dir(p)).map(Resolved::Folder);
    }
    if let Some(f) = rules::home_folder(text)
        && let Some(path) = home_folder(f)
        && plain_dir(&path)
    {
        return Some(Resolved::Folder(path));
    }
    resolve_app(&INDEX, cfg, text).map(Resolved::App)
}

/// An installed app by name: Windows' own apps, the Start menu's apps and
/// shortcuts, App Paths. Never a path.
fn resolve_app(index: &Mutex<Option<Index>>, cfg: &OpenConfig, text: &str) -> Option<AppEntry> {
    if let Some(e) = rules::well_known(text, &super::system_dirs()) {
        return Some(e);
    }
    let matched = {
        let mut index = index.lock().unwrap_or_else(|e| e.into_inner());
        cached_match(&mut index, cfg, text)
    };
    if let Some(mut e) = matched {
        if e.exe.is_none()
            && cfg.app_paths
            && let Launch::AppsFolder(id) = &e.launch
            && let Some(key) = rules::app_paths_key(id)
        {
            e.exe = app_path(&key);
        }
        return Some(e);
    }
    if cfg.app_paths
        && let Some(key) = rules::app_paths_key(text)
        && let Some(exe) = app_path(&key)
    {
        let name = rules::exe_stem(&exe);
        return Some(AppEntry {
            name,
            launch: Launch::Shell(exe.clone()),
            exe: Some(exe),
            package: None,
            fresh: false,
        });
    }
    None
}

/// An existing folder (a link to one counts; a file never does).
fn plain_dir(path: &str) -> bool {
    Path::new(path).is_dir()
}

fn known_path(id: &GUID) -> Option<String> {
    // SAFETY: the returned string is freed with CoTaskMemFree once copied.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

fn home_folder(f: HomeFolder) -> Option<String> {
    known_path(&match f {
        HomeFolder::Profile => FOLDERID_Profile,
        HomeFolder::Desktop => FOLDERID_Desktop,
        HomeFolder::Documents => FOLDERID_Documents,
        HomeFolder::Downloads => FOLDERID_Downloads,
        HomeFolder::Pictures => FOLDERID_Pictures,
        HomeFolder::Music => FOLDERID_Music,
        HomeFolder::Videos => FOLDERID_Videos,
    })
}

fn take(p: PWSTR) -> Option<String> {
    // SAFETY: a shell-allocated string, freed once copied.
    unsafe {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// The Start menu's app list: shell:AppsFolder, display and parsing names.
fn apps_folder_entries() -> Vec<AppEntry> {
    let known = |guid: &str| {
        let id = GUID::try_from(guid.trim_start_matches('{').trim_end_matches('}')).ok()?;
        known_path(&id)
    };
    let mut out = Vec::new();
    // SAFETY: shell enumeration on this thread's STA; strings are freed by `take`.
    unsafe {
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else {
            return out;
        };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else {
            return out;
        };
        for _ in 0..5000 {
            let mut one = [None];
            let mut n = 0u32;
            if items.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(item) = one[0].take() else { break };
            let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok().and_then(take);
            let parsing = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok().and_then(take);
            if let (Some(name), Some(parsing)) = (name, parsing)
                && let Some(e) = rules::apps_folder_entry(&name, &parsing, &known)
            {
                out.push(e);
            }
        }
    }
    out
}

/// Start menu shortcuts under `dir` (four folders deep at most): each .lnk
/// by its file name. A shortcut to a document or a web page is no app.
fn shortcut_entries(dir: &Path, depth: usize, out: &mut Vec<AppEntry>, excluded: &mut Vec<AppEntry>) {
    if depth > 4 || out.len() > 5000 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.filter_map(Result::ok) {
        let path = e.path();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            shortcut_entries(&path, depth + 1, out, excluded);
            continue;
        }
        let is_lnk = path.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"));
        let (Some(stem), Some(lnk)) = (path.file_stem().and_then(|s| s.to_str()), path.to_str()) else {
            continue;
        };
        if !is_lnk {
            continue;
        }
        let exe = shortcut_target(lnk);
        let is_app = exe.as_deref().is_none_or(|t| t.to_lowercase().ends_with(".exe"));
        let entry = AppEntry {
            name: stem.to_string(),
            launch: Launch::Shell(lnk.to_string()),
            exe,
            package: None,
            fresh: false,
        };
        if is_app {
            out.push(entry);
        } else {
            excluded.push(entry);
        }
    }
}

/// The program a shortcut starts (None for an installer-advertised one).
fn shortcut_target(lnk: &str) -> Option<String> {
    shortcut_details(lnk).map(|(target, _)| target)
}

fn shortcut_details(lnk: &str) -> Option<(String, String)> {
    let wide = wide(lnk);
    // SAFETY: an in-process shell link object, loaded read-only.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Load(PCWSTR(wide.as_ptr()), STGM_READ)
            .ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .ok()?;
        let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        let raw = String::from_utf16_lossy(&buf[..n]);
        let mut args = [0u16; 32768];
        link.GetArguments(&mut args).ok()?;
        let n = args.iter().position(|c| *c == 0).unwrap_or(args.len());
        (!raw.is_empty()).then(|| (expand_env(&raw), String::from_utf16_lossy(&args[..n])))
    }
}

/// `%ProgramFiles%\...` with the variables filled in.
fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) => {
                let var = &after[..j];
                match std::env::var(var) {
                    Ok(v) if !var.is_empty() => out.push_str(&v),
                    _ => {
                        out.push('%');
                        out.push_str(var);
                        out.push('%');
                    }
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// App Paths: this user's, then the machine's, `<key>` default value.
fn app_path(key: &str) -> Option<String> {
    let sub = wide(&format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{key}"));
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut buf = vec![0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        // SAFETY: buf holds len bytes; the value is a string (expanded by the call).
        let ok = unsafe {
            RegGetValueW(
                root,
                PCWSTR(sub.as_ptr()),
                PCWSTR::null(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut _),
                Some(&mut len),
            )
        }
        .is_ok();
        if ok {
            let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
            let path = String::from_utf16_lossy(&buf[..n]).trim().trim_matches('"').to_string();
            // A relative value would be found from the current folder (S2),
            // a network one is not looked at.
            if rules::app_path_value(&path) && Path::new(&path).is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// ShellExecuteEx "open": the started process id when the shell reports one.
/// `folder` opens `file` with the Folder class (File Explorer), never with a
/// folder's own handler.
fn shell_execute(file: &str, params: Option<&str>, folder: bool) -> Result<Option<u32>, String> {
    let (verb, file_w, class) = (wide("open"), wide(file), wide("Folder"));
    let params_w = params.map(wide);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS
            | SEE_MASK_FLAG_NO_UI
            | SEE_MASK_NOASYNC
            | if folder { SEE_MASK_CLASSNAME } else { 0 },
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file_w.as_ptr()),
        lpParameters: params_w.as_ref().map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        lpClass: if folder { PCWSTR(class.as_ptr()) } else { PCWSTR::null() },
        ..Default::default()
    };
    // SAFETY: every string outlives the call; the process handle is closed here.
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| format!("open_failed: {}", e.message()))?;
        if info.hProcess.is_invalid() {
            return Ok(None);
        }
        let pid = GetProcessId(info.hProcess);
        let _ = CloseHandle(info.hProcess);
        Ok((pid != 0).then_some(pid))
    }
}

/// What a start says when it is over: the process id, or why there is none.
type Started = Result<u32, String>;

/// [`activate_store`] on a thread of its own: on a busy computer Windows answers after the app is already in its
/// window, and an `open` waits for no more than that.
fn activate_aside(aumid: &str) -> mpsc::Receiver<Started> {
    let (send, reply) = mpsc::channel();
    let id = aumid.to_string();
    let _ = std::thread::Builder::new()
        .name("heffy-activate".into())
        .spawn(move || {
            // SAFETY: COM for this thread only, undone before it ends.
            let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
            let answer = activate_store(&id);
            if let Ok(pid) = answer {
                // SAFETY: lets the new process take the foreground itself.
                let _ = unsafe { AllowSetForegroundWindow(pid) };
            }
            let _ = send.send(answer);
            if com {
                // SAFETY: pairs the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
        });
    reply // without a thread there is no sender: "did not start"
}

/// A Store app through the activation manager: its process id.
fn activate_store(aumid: &str) -> Started {
    let id = wide(aumid);
    // SAFETY: an out-of-process COM call with strings that outlive it.
    unsafe {
        let m: IApplicationActivationManager =
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)
                .map_err(|e| format!("open_failed: {}", e.message()))?;
        m.ActivateApplication(PCWSTR(id.as_ptr()), PCWSTR::null(), AO_NONE)
            .map_err(|e| format!("open_failed: {}", e.message()))
    }
}

/// Visible app windows, topmost first: (raw HWND, owning app pid). The
/// shell's own windows and Heffy's overlays are left out; minimized ones
/// stay (they can be restored).
fn app_windows() -> Vec<(isize, u32)> {
    probe::raw_windows()
        .into_iter()
        .filter(|w| {
            w.visible
                && !w.cloaked
                && !w.tool
                && !winlist::is_overlay(&w.class, w.pid)
                && !rules::is_shell_window(&w.class)
                && (w.iconic || w.bounds[2] > w.bounds[0] && w.bounds[3] > w.bounds[1])
        })
        .map(|w| (w.hwnd, winlist::owner(&w).0))
        .collect()
}

/// The app's topmost window when it already runs.
fn running_window(entry: &AppEntry) -> Option<(isize, u32)> {
    let mut images: HashMap<u32, Option<String>> = HashMap::new();
    app_windows().into_iter().find(|(_, pid)| {
        images
            .entry(*pid)
            .or_insert_with(|| probe::image_path(*pid))
            .as_deref()
            .is_some_and(|image| rules::runs_as(entry, image))
    })
}

/// The bound instance's topmost window (minimized ones too).
fn target_window(t: TargetBinding) -> Option<HWND> {
    if probe::start_time(t.pid) != Some(t.start_time) {
        return None;
    }
    app_windows()
        .into_iter()
        .find(|(_, pid)| *pid == t.pid)
        .map(|(h, _)| probe::hwnd(h))
}

fn open_app_window(entry: &AppEntry, wait: Duration, resolve_time: Duration) -> Result<(isize, u32), String> {
    let start = Instant::now();
    let (h, pid) = if !entry.fresh
        && !entry.opens_settings_page()
        && let Some(w) = running_window(entry)
    {
        w
    } else {
        launch(entry, wait)?
    };
    // A window of Heffy or its brain stays where it is.
    if probe::is_own_pid(pid) || (h != 0 && probe::is_own_window(probe::hwnd(h))) {
        return Err(rules::OWN_APP.into());
    }
    if h != 0 {
        bring_forward(probe::hwnd(h));
    }
    eprintln!(
        "open: resolve {} ms, window {} ms",
        resolve_time.as_millis(),
        start.elapsed().as_millis()
    );
    Ok((h, pid))
}

/// Start the app, then wait for its window. A Settings page can reuse the
/// open window. Launchers like calc.exe can hand off to another process.
fn launch(entry: &AppEntry, wait: Duration) -> Result<(isize, u32), String> {
    let before: HashSet<isize> = app_windows().into_iter().map(|(h, _)| h).collect();
    let mut images: HashMap<u32, Option<String>> = HashMap::new();
    let mut find = |started: Option<u32>| {
        find_launch_window(entry, &before, started, app_windows(), |p| {
            images
                .entry(p)
                .or_insert_with(|| probe::image_path(p))
                .as_deref()
                .is_some_and(|image| rules::runs_as(entry, image))
        })
    };
    let pid = match &entry.launch {
        Launch::AppsFolder(id) if id.contains('!') => match window_or_answer(&activate_aside(id), || find(None)) {
            Waited::Window(w) => return Ok(w),
            Waited::Answer(Ok(pid)) => Some(pid),
            // A well-known Store app Windows cannot activate (Windows 10,
            // LTSC): its System32 program, by full path.
            Waited::Answer(Err(e)) => match rules::store_fallback(id, &super::system_dirs()) {
                Some(file) if Path::new(&file).is_file() => shell_execute(&file, None, false)?,
                _ => return Err(e),
            },
        },
        Launch::AppsFolder(id) => shell_execute(&format!(r"shell:AppsFolder\{id}"), None, false)?,
        Launch::Shell(file) => shell_execute(file, None, false)?,
    };
    if let Some(pid) = pid {
        // SAFETY: lets the new process take the foreground itself.
        let _ = unsafe { AllowSetForegroundWindow(pid) };
    }
    let deadline = Instant::now() + wait;
    loop {
        if let Some(w) = find(pid) {
            return Ok(w);
        }
        if Instant::now() >= deadline {
            // Started, but no window yet: nothing to bring forward.
            return Ok((0, pid.unwrap_or(0)));
        }
        std::thread::sleep(WINDOW_POLL);
    }
}

const WINDOW_POLL: Duration = Duration::from_millis(25);

/// What came first of a Store app's start.
#[derive(Debug, PartialEq, Eq)]
enum Waited {
    Window((isize, u32)),
    Answer(Started),
}

/// The app's window is found once the app is inside its frame ([`winlist::owner`]). That is also when it takes keys:
/// what is typed into the empty frame before is lost (measured with the calculator).
fn window_or_answer(start: &mpsc::Receiver<Started>, mut find: impl FnMut() -> Option<(isize, u32)>) -> Waited {
    loop {
        match start.recv_timeout(WINDOW_POLL) {
            Ok(answer) => return Waited::Answer(answer),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Waited::Answer(Err("open_failed: Windows did not start the app".into()));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(w) = find() {
                    return Waited::Window(w);
                }
            }
        }
    }
}

#[test]
fn a_store_app_is_open_once_its_window_is_there() {
    let (send, start) = mpsc::channel();
    let mut looks = 0;
    let first = window_or_answer(&start, || {
        looks += 1;
        (looks == 3).then_some((7, 42))
    });
    assert_eq!(first, Waited::Window((7, 42)), "Windows has not answered yet");
    // Without a window it is Windows' answer that counts, whatever it says.
    for answer in [Ok(42), Err("open_failed: not installed".to_string())] {
        send.send(answer.clone()).unwrap();
        assert_eq!(window_or_answer(&start, || None), Waited::Answer(answer));
    }
    drop(send);
    assert!(matches!(window_or_answer(&start, || None), Waited::Answer(Err(_))));
}

fn find_launch_window(
    entry: &AppEntry,
    before: &HashSet<isize>,
    launched_pid: Option<u32>,
    windows: Vec<(isize, u32)>,
    mut is_app: impl FnMut(u32) -> bool,
) -> Option<(isize, u32)> {
    let settings_page = entry.opens_settings_page();
    windows.into_iter().find(|(h, pid)| {
        if settings_page {
            // The shell may report a broker PID while Settings handles the URI.
            is_app(*pid)
        } else {
            !before.contains(h) && (Some(*pid) == launched_pid || is_app(*pid))
        }
    })
}

#[test]
fn opening_a_settings_page_finds_an_already_open_settings_window() {
    let dirs = super::system_dirs();
    let sound = rules::well_known("Sound settings", &dirs).unwrap();
    let explorer = rules::well_known("File Explorer", &dirs).unwrap();
    let before = HashSet::from([10, 20]);
    let windows = vec![(30, 3), (20, 2), (10, 1)];
    let image = |pid| match pid {
        1 => r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe",
        2 => r"C:\Windows\explorer.exe",
        _ => r"C:\Windows\System32\RuntimeBroker.exe",
    };
    assert_eq!(
        find_launch_window(&sound, &before, Some(3), windows.clone(), |p| rules::runs_as(
            &sound,
            image(p)
        )),
        Some((10, 1)),
    );
    assert_eq!(
        find_launch_window(&explorer, &before, None, windows, |p| rules::runs_as(
            &explorer,
            image(p)
        )),
        None,
    );
}

/// A program file that is Heffy's ([`winlist::is_own_image`]).
fn is_own_file(path: &str) -> bool {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    winlist::is_own_image(path, &exe)
}

#[derive(Debug, PartialEq, Eq)]
enum FocusDecision {
    Done,
    RetryAttach,
    RetryRestore,
    GiveUp,
}

/// A window owned by the requested one counts too (its dialog). Another window
/// of the same app counts only after a second try: it may be an older one.
fn focus_decision(front: (isize, u32), target: (isize, u32), attempt: usize) -> FocusDecision {
    let same_app = front.1 != 0 && front.1 == target.1;
    if front.0 != 0 && (front.0 == target.0 || (attempt > 0 && same_app)) {
        return FocusDecision::Done;
    }
    match attempt {
        0 => FocusDecision::RetryAttach,
        1 => FocusDecision::RetryRestore,
        _ => FocusDecision::GiveUp,
    }
}

fn foreground_owner() -> (isize, u32) {
    // SAFETY: read-only queries. A missing foreground has no owner.
    let root = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
    (root.0 as isize, probe::owner_of(root).0)
}

fn wait_for_foreground(target: (isize, u32), attempt: usize, wait: Duration, limit: Instant) -> FocusDecision {
    let deadline = (Instant::now() + wait).min(limit);
    let mut asked = Instant::now();
    loop {
        // A window that has just opened takes a moment to accept: ask again.
        if attempt < 2 && asked.elapsed() >= Duration::from_millis(50) {
            attach_and_activate(probe::hwnd(target.0));
            asked = Instant::now();
        }
        let decision = focus_decision(foreground_owner(), target, attempt);
        let left = deadline.saturating_duration_since(Instant::now());
        if decision == FocusDecision::Done || left.is_zero() {
            return decision;
        }
        std::thread::sleep(left.min(Duration::from_millis(15)));
    }
}

fn attach_and_activate(h: HWND) {
    // SAFETY: plain window calls; the input queues are detached again.
    unsafe {
        let theirs = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let mine = GetCurrentThreadId();
        let attached = theirs != 0 && theirs != mine && AttachThreadInput(mine, theirs, true).as_bool();
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        if attached {
            let _ = AttachThreadInput(mine, theirs, false);
        }
    }
}

/// Bring the requested window forward without input events. Windows may
/// refuse activation; verify the actual foreground before reporting success.
pub fn bring_forward(h: HWND) -> bool {
    if h.0.is_null() || probe::is_own_window(h) {
        return false;
    }
    let target = (h.0 as isize, probe::owner_of(h).0);
    if target.1 == 0 || probe::is_own_pid(target.1) {
        return false;
    }
    // Only skip activation if this very window is already in front. A
    // different window of the same app may be there when we open a new one.
    if foreground_owner().0 == target.0 {
        return true;
    }
    let pid = probe::pid_of(h);
    let same_window = || pid != 0 && probe::pid_of(h) == pid && probe::owner_of(h).0 == target.1;
    let limit = Instant::now() + Duration::from_millis(550);
    // SAFETY: restore only the requested window if it is minimized.
    unsafe {
        if IsHungAppWindow(h).as_bool() {
            // It answers no window call: ask without waiting for it.
            let _ = ShowWindowAsync(h, SW_RESTORE);
            return false;
        }
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
    }
    attach_and_activate(h);
    let mut decision = wait_for_foreground(target, 0, Duration::from_millis(250), limit);
    if decision == FocusDecision::RetryAttach && Instant::now() < limit && same_window() {
        attach_and_activate(h);
        decision = wait_for_foreground(target, 1, Duration::from_millis(120), limit);
    }
    if decision == FocusDecision::RetryRestore && Instant::now() < limit && same_window() {
        // SAFETY: minimize and restore only the chosen app's window.
        unsafe {
            let _ = ShowWindow(h, SW_MINIMIZE);
            if same_window() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
        }
        decision = wait_for_foreground(target, 2, Duration::from_millis(120), limit);
    }
    if decision != FocusDecision::Done {
        eprintln!("open: Windows kept another window in front");
    }
    decision == FocusDecision::Done
}

#[test]
fn open_focus_decides_when_to_retry_or_give_up() {
    let target = (10, 100);
    for attempt in 0..=2 {
        assert_eq!(focus_decision(target, target, attempt), FocusDecision::Done);
        let other = if attempt == 0 {
            FocusDecision::RetryAttach
        } else {
            FocusDecision::Done
        };
        assert_eq!(focus_decision((11, 100), target, attempt), other);
    }
    for front in [(20, 200), (0, 0), (0, 100)] {
        assert_eq!(focus_decision(front, target, 0), FocusDecision::RetryAttach);
        assert_eq!(focus_decision(front, target, 1), FocusDecision::RetryRestore);
        assert_eq!(focus_decision(front, target, 2), FocusDecision::GiveUp);
    }
    assert_eq!(focus_decision((20, 0), (10, 0), 2), FocusDecision::GiveUp);
}

/// A program file's description ("Google Chrome", "Notepad"), from its
/// version resource.
pub fn file_description(image: &str) -> Option<String> {
    let path = wide(image);
    // SAFETY: the version block is sized by the first call and read in place;
    // a value is sliced only after `in_block` puts it wholly inside the block.
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(path.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(path.as_ptr()), None, size, block.as_mut_ptr() as *mut _).ok()?;
        let bounds = (block.as_ptr() as usize, block.len());
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let translation = wide(r"\VarFileInfo\Translation");
        let langs: Vec<(u16, u16)> = if VerQueryValueW(
            block.as_ptr() as *const _,
            PCWSTR(translation.as_ptr()),
            &mut ptr,
            &mut len,
        )
        .as_bool()
            && len >= 4
            && in_block(bounds, ptr as usize, len as usize, 2)
        {
            std::slice::from_raw_parts(ptr as *const u16, (len / 2) as usize)
                .chunks_exact(2)
                .map(|c| (c[0], c[1]))
                .collect()
        } else {
            Vec::new()
        };
        for (lang, cp) in langs.into_iter().chain([(0x0409, 0x04B0), (0x0409, 0x04E4)]) {
            let key = wide(&format!(r"\StringFileInfo\{lang:04x}{cp:04x}\FileDescription"));
            if VerQueryValueW(block.as_ptr() as *const _, PCWSTR(key.as_ptr()), &mut ptr, &mut len).as_bool()
                && len > 1
                && in_block(bounds, ptr as usize, (len as usize).saturating_mul(2), 2)
            {
                let s = std::slice::from_raw_parts(ptr as *const u16, len as usize);
                let n = s.iter().position(|c| *c == 0).unwrap_or(s.len());
                let d = String::from_utf16_lossy(&s[..n]).trim().to_string();
                if !d.is_empty() {
                    return Some(d.chars().take(120).collect());
                }
            }
        }
        None
    }
}
