//! `heffy-app`: Heffy for Windows as a desktop app. A tray icon, a
//! panel (WebView2), hold-to-talk voice, the companion overlay and the brain
//! it starts and keeps. The CLI client `heffy-windows` stays for scripts.
#![cfg_attr(not(test), windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]

mod audio;
mod autostart;
mod brainhost;
mod companion;
mod contracts;
mod controller;
mod crash_report;
mod desk;
mod diag_export;
mod history;
mod home_acl;
mod hotkeys;
mod keys;
mod overlay;
mod owner;
mod preflight;
mod protect;
mod seal;
mod settings;
mod settings_migrate;
mod ui;
mod update;

/// Before anything else runs: DLLs load only from System32 (never the
/// current folder, PATH or the app's own folder), the current folder is
/// System32, and WebView2 takes
/// nothing from the environment (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`
/// could open a debugging port that drives the panel,
/// `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` could load another browser).
fn harden() -> Result<(), String> {
    // The current folder is System32 (S2): ShellExecuteEx and a bare program
    // name look there first, never in the folder Heffy was started from.
    // DLLs load from System32 only (S4b): WebView2Loader is linked in, so
    // the app's own folder is not needed either.
    #[cfg(windows)]
    heffy_windows::win::harden_process()?;
    let names: Vec<std::ffi::OsString> = std::env::vars_os()
        .map(|(k, _)| k)
        .filter(|k| is_webview2_env(&k.to_string_lossy()))
        .collect();
    for k in names {
        // SAFETY: main's first call; no other thread exists yet to read the
        // environment.
        unsafe { std::env::remove_var(&k) };
    }
    Ok(())
}

/// Exit code of a helper or CLI start that failed (one log line, no dialog).
pub const EXIT_FAILED: i32 = 1;
/// Exit code of a helper or CLI start that refuses to run with administrator rights.
pub const EXIT_ELEVATED: i32 = 3;

/// What kind of start this is: only the interactive GUI start may show a dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartKind {
    /// The person opened Heffy (Start menu, shortcut, sign-in entry).
    InteractiveGui,
    /// `--repair-home-access`: the elevated folder-permission helper.
    Repair,
    /// `--finish-update ...`: heffy-handoff, the update waiter the app starts.
    Handoff,
    /// Any other flag (`--self-test`, `--headless-test`, `--ui-demo`, ...): a CLI path.
    Subcommand,
}

/// What `main` runs for a start, from the same decision that says whether a
/// failure may be a dialog ([`Decision`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The panel (`controller::run`).
    Panel,
    /// The elevated folder-permission helper.
    Repair,
    /// The update waiter (`update::finish`).
    Handoff,
    /// A CLI path `controller::run` parses (`--self-test`, `--headless-test`,
    /// an option this build rejects, anything unknown).
    Cli,
    /// `overlay::demo`.
    OverlayDemo,
    /// `overlay::sheet`.
    CompanionSheet,
    /// `ui::demo`.
    UiDemo,
    /// `audio::mic_test`.
    MicTest,
}

/// One decision for a start: what runs, which kind of start it is, and
/// whether a failure may be a dialog. Only the interactive GUI start gets
/// `dialog`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    pub kind: StartKind,
    pub route: Route,
    pub dialog: bool,
}

/// How a failed or elevated start reports its problem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report {
    /// Write one line to a sink and exit with this code; never a dialog.
    Log(i32),
    /// Only the interactive GUI start: the message box (and only when the
    /// silent unelevated relaunch also failed, or the app itself cannot start).
    Dialog,
}

/// What an elevated interactive GUI start does: relaunch itself first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElevatedStep {
    /// The unelevated copy started: this elevated copy exits with this code, silently.
    Exit(i32),
    /// The relaunch failed: the existing message is shown, then it exits.
    ShowMessage,
}

/// One decision for a start: what runs and whether a failure may be a
/// dialog. `exe` is this program's own path (`None` when it could not be
/// found); `debug` is `cfg!(debug_assertions)`. The update waiter is
/// heffy.exe copied as heffy-handoff.exe, so its identity alone keeps even a
/// bare start of it out of the GUI.
pub fn decide(exe: Option<&std::path::Path>, args: &[String], debug: bool) -> Decision {
    let named_waiter = exe
        .and_then(std::path::Path::file_name)
        .is_some_and(|n| n.eq_ignore_ascii_case("heffy-handoff.exe"));
    if named_waiter || args.first().is_some_and(|a| a.as_str() == update::FINISH_FLAG) {
        return Decision {
            kind: StartKind::Handoff,
            route: Route::Handoff,
            dialog: false,
        };
    }
    if args.first().is_some_and(|a| a.as_str() == home_acl::REPAIR_FLAG) {
        return Decision {
            kind: StartKind::Repair,
            route: Route::Repair,
            dialog: false,
        };
    }
    // The panel takes no argument, or only `--fake`; in debug builds also
    // `--brain URL` (a URL, never another option: `--brain --self-test` is
    // the CLI) and `--no-brain`. Release builds reject `--brain` and
    // `--no-brain`, so there they are CLI paths and never get a dialog.
    let mut gui = true;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--fake" => {}
            "--no-brain" if debug => {}
            "--brain" if debug => {
                if !matches!(it.next(), Some(v) if !v.starts_with("--")) {
                    gui = false;
                }
            }
            _ => gui = false,
        }
    }
    if gui {
        return Decision {
            kind: StartKind::InteractiveGui,
            route: Route::Panel,
            dialog: true,
        };
    }
    // A CLI path: one line and a code, never a dialog. The demonstration
    // tools start by their first argument.
    let route = match args.first().map(String::as_str) {
        Some("--overlay-demo") => Route::OverlayDemo,
        Some("--companion-sheet") => Route::CompanionSheet,
        Some("--ui-demo") => Route::UiDemo,
        Some("--mic-test") => Route::MicTest,
        _ => Route::Cli,
    };
    Decision {
        kind: StartKind::Subcommand,
        route,
        dialog: false,
    }
}

/// How a failed or elevated start reports its problem: one line in a sink
/// and a code for every helper or CLI path; a dialog only for the GUI.
pub fn failure_report(decision: Decision, elevated: bool) -> Report {
    if decision.dialog {
        Report::Dialog
    } else if elevated {
        Report::Log(EXIT_ELEVATED)
    } else {
        Report::Log(EXIT_FAILED)
    }
}

/// An elevated start: `None` means the interactive GUI (relaunch unelevated
/// first, silently); a helper or CLI path reports one line and exits.
pub fn elevated_report(decision: Decision) -> Option<Report> {
    (!decision.dialog).then_some(Report::Log(EXIT_ELEVATED))
}

/// After the unelevated relaunch was tried: the elevated copy exits silently
/// on success and shows the existing message only when the relaunch failed.
pub fn after_relaunch(relaunch: Result<(), String>) -> ElevatedStep {
    match relaunch {
        Ok(()) => ElevatedStep::Exit(0),
        Err(_) => ElevatedStep::ShowMessage,
    }
}

/// Fixed, single-line diagnostics for the sinks: no raw argument, no raw
/// error — those go to the console only.
fn fixed_line(route: Route) -> &'static str {
    match route {
        Route::Panel => "Heffy could not start.",
        Route::Repair => "The Heffy folder permission repair failed.",
        Route::Handoff => "The update was not installed.",
        Route::Cli => "The Heffy command did not finish.",
        Route::OverlayDemo | Route::UiDemo | Route::MicTest | Route::CompanionSheet => {
            "The Heffy demonstration did not run."
        }
    }
}

/// One fixed line about a start that could not even make itself safe.
const HARDEN_FAILED: &str = "Heffy could not make its own start safe, so it stopped.";
/// One fixed line about a start that could not check its token.
const CHECK_FAILED: &str = "Heffy could not check its Windows permissions.";

/// One fixed line about a failed or refused start, and the detailed error on
/// the console only. A start that is (or may be) elevated never writes the
/// app log: its path comes from the environment, a link may be planted
/// there, and an elevated writer could create, append to or rotate a file a
/// person planted. Such a line goes to the logs folder of the Windows
/// directory (created only by administrators; the directory comes from the
/// API, never the environment).
fn diagnostic(line: &str, detail: Option<&str>, trusted_only: bool) {
    eprintln!("heffy: {line}");
    if let Some(d) = detail {
        eprintln!("heffy: {d}");
    }
    if trusted_only {
        trusted_line(line);
        return;
    }
    let path = controller::applog::default_path();
    controller::applog::init(&path);
    controller::applog::log(line);
}

/// The trusted sink for a start that is (or may be) elevated: one line in
/// the logs folder of the Windows directory. The folder and file are never
/// rotated or renamed, and a planted link or directory is left alone.
#[cfg(windows)]
fn trusted_line(line: &str) -> bool {
    trusted_line_in(
        std::path::Path::new(&heffy_windows::win::system_dirs().windows),
        line,
        &admin_owner,
    )
}

/// Who may own the trusted chain: only the system, the Administrators
/// group or TrustedInstaller. The folders are made by the elevated helper
/// and inherit that owner; a folder or file owned by anyone else was
/// planted.
fn admin_owner(sd: &heffy_windows::trust::Security) -> bool {
    // A NULL DACL grants everyone everything, so the owner alone proves
    // nothing about who may change the folder or file: such a chain is
    // refused like a planted one.
    sd.dacl.is_some()
        && sd
            .owner
            .as_deref()
            .is_some_and(|o| heffy_windows::trust::SYSTEM_SIDS.contains(&o))
}

#[cfg(windows)]
fn trusted_line_in(
    windows_dir: &std::path::Path,
    line: &str,
    owner_ok: &dyn Fn(&heffy_windows::trust::Security) -> bool,
) -> bool {
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Storage::FileSystem::{
        FILE_APPEND_DATA, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        FILE_SHARE_WRITE, READ_CONTROL,
    };
    if windows_dir.as_os_str().is_empty() {
        return false;
    }
    // Every directory of the chain, held open and proven real (a plain
    // directory, no reparse point, the expected owner) before anything
    // below it is opened: a planted link or directory is never followed,
    // and a held handle cannot be renamed or deleted, so nothing can be
    // swapped in between the check and the write.
    let chain = [
        windows_dir.to_path_buf(),
        windows_dir.join("Logs"),
        windows_dir.join("Logs").join("Heffy"),
    ];
    let mut held = Vec::new();
    for path in chain.iter() {
        let dir = match hold_dir(path) {
            // Only a plain directory owned as expected: a planted link or
            // directory is never followed, and nothing is created inside
            // one either.
            Ok(f) if trusted_dir(&f, owner_ok) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if std::fs::create_dir(path).is_err() {
                    return false;
                }
                match hold_dir(path) {
                    Ok(f) if trusted_dir(&f, owner_ok) => f,
                    _ => return false,
                }
            }
            _ => return false,
        };
        held.push(dir);
    }
    // The file: opened without following links (OPEN_REPARSE_POINT),
    // validated through its own handle — a plain file, no reparse point,
    // one name (no hard link), the expected owner — and then written
    // through that same handle, never by name again.
    let log = chain[chain.len() - 1].join("heffy.log");
    let open = |create_new: bool| {
        // READ_CONTROL with the append right: the owner is read through the
        // same held handle, never by name. `append` says so to the standard
        // library too: before Rust 1.99 it makes no file without it.
        OpenOptions::new()
            .append(true)
            .create_new(create_new)
            .access_mode(FILE_APPEND_DATA.0 | READ_CONTROL.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&log)
    };
    let mut file = match open(false) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match open(true) {
            Ok(f) => f,
            _ => return false,
        },
        _ => return false,
    };
    let Some((sd, _)) = heffy_windows::trust::file_security(&file) else {
        return false;
    };
    let mut info = ByHandleInfo::default();
    // SAFETY: a live handle the checks above held on to, and a struct of
    // the documented layout.
    let read = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0;
    if !read
        || info.attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || info.attributes & 0x10 != 0 // FILE_ATTRIBUTE_DIRECTORY
        || info.links != 1
        || !owner_ok(&sd)
    {
        return false;
    }
    file.write_all(format!("heffy: {line}\r\n").as_bytes()).is_ok()
}

/// One directory of the trusted sink, held open so nothing can be renamed
/// or replaced under it while the write happens. The access carries a data
/// right — `FILE_LIST_DIRECTORY`, a directory's read-data access — plus
/// `SYNCHRONIZE`, so the open takes part in share checks, and the share
/// mode grants no delete: a rename needs delete access and fails with a
/// sharing violation while this handle is held. An attribute-only access
/// would not take part in the checks, and the directory could be swapped
/// mid-write. `OPEN_REPARSE_POINT` opens a link as itself, which
/// [`trusted_dir`] then refuses.
#[cfg(windows)]
fn hold_dir(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
        FILE_SHARE_WRITE, READ_CONTROL,
    };
    const FILE_LIST_DIRECTORY: u32 = 0x0001;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    // FILE_SHARE_READ | FILE_SHARE_WRITE only, never FILE_SHARE_DELETE.
    std::fs::OpenOptions::new()
        .access_mode(READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0 | FILE_LIST_DIRECTORY | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
}

/// What `GetFileInformationByHandle` says about an open file (the stable
/// read through the handle, not the name): its attributes, including a
/// reparse point, and how many names it has (a hard link has more than
/// one).
#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct ByHandleInfo {
    attributes: u32,
    created: [u32; 2],
    accessed: [u32; 2],
    written: [u32; 2],
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandle(file: *mut std::ffi::c_void, info: *mut ByHandleInfo) -> i32;
}

#[cfg(windows)]
fn trusted_dir(file: &std::fs::File, owner_ok: &dyn Fn(&heffy_windows::trust::Security) -> bool) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    match (file.metadata(), heffy_windows::trust::file_security(file)) {
        (Ok(m), Some((sd, _))) => {
            m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 && owner_ok(&sd)
        }
        _ => false,
    }
}

#[cfg(not(windows))]
fn trusted_line(_line: &str) -> bool {
    false
}

/// A start's effects, given: the production `main` passes the real ones, so
/// tests can run the production decision and dispatch with recorders and
/// prove which paths a helper or CLI start can reach.
struct Effects<'a> {
    /// Making the process safe before anything else runs.
    harden: &'a dyn Fn() -> Result<(), String>,
    /// The token check: `Ok(true)` with administrator rights.
    elevated: &'a dyn Fn() -> Result<bool, String>,
    /// The unelevated relaunch of an elevated GUI start.
    relaunch: &'a dyn Fn() -> Result<(), String>,
    /// The elevated folder-permission helper.
    repair: &'a dyn Fn() -> Result<(), String>,
    /// The update waiter: its exit code (0 done, 3010 done with a restart
    /// of Windows due).
    handoff: &'a dyn Fn(&[String]) -> Result<i32, String>,
    /// The panel and the CLI paths `controller::run` parses.
    controller: &'a dyn Fn(&[String]) -> Result<(), String>,
    /// The demonstration tools (debug builds).
    overlay_demo: &'a dyn Fn() -> Result<(), String>,
    companion_sheet: &'a dyn Fn(&[String]) -> Result<(), String>,
    ui_demo: &'a dyn Fn() -> Result<(), String>,
    mic_test: &'a dyn Fn() -> Result<(), String>,
    /// The one message box, the interactive GUI's last resort.
    dialog: &'a mut dyn FnMut(&str, Option<&str>),
    /// One fixed line in a sink (`true`: the trusted one), the detailed
    /// error on the console only.
    line: &'a mut dyn FnMut(&str, Option<&str>, bool),
    /// Ends the process with this code (recorded in tests).
    exit: &'a dyn Fn(i32) -> i32,
}

/// The whole production start, on the decision [`decide`] made, with every
/// effect given. Returns the exit code. Only the interactive GUI start can
/// reach `dialog`; helpers and CLI paths leave one line and a code.
fn start(decision: Decision, args: &[String], debug: bool, fx: &mut Effects) -> i32 {
    if let Err(e) = (fx.harden)() {
        // The token is not checked yet, so the line goes to the trusted sink.
        return finish(fx, HARDEN_FAILED, Some(&e), failure_report(decision, false), true);
    }
    // The repair helper runs elevated by design and never touches the app
    // log. It takes no path or other argument from anyone. The sink is
    // chosen after the token check: without administrator rights the
    // helper cannot write the trusted sink (only administrators can
    // create it), so its refusal goes to the app log it can write.
    if decision.route == Route::Repair {
        return match (fx.elevated)() {
            Err(e) => finish(fx, CHECK_FAILED, Some(&e), failure_report(decision, false), true),
            Ok(false) => finish(
                fx,
                fixed_line(Route::Repair),
                Some("The repair helper runs only with administrator rights."),
                failure_report(decision, false),
                false,
            ),
            Ok(true) => match (fx.repair)() {
                Ok(()) => (fx.exit)(0),
                Err(e) => finish(
                    fx,
                    fixed_line(Route::Repair),
                    Some(&e),
                    failure_report(decision, false),
                    true,
                ),
            },
        };
    }
    let elevated = match (fx.elevated)() {
        Ok(e) => e,
        Err(e) => return finish(fx, CHECK_FAILED, Some(&e), failure_report(decision, false), true),
    };
    if elevated {
        if let Some(report) = elevated_report(decision) {
            return finish(fx, home_acl::ADMIN_MESSAGE, None, report, true);
        }
        // The person opened the panel as administrator: start it again with
        // their own (unelevated) token and leave without a word. Only when
        // the relaunch fails is the existing message shown, with why.
        let relaunch = (fx.relaunch)();
        if let ElevatedStep::Exit(code) = after_relaunch(relaunch.clone()) {
            return (fx.exit)(code);
        }
        return dialog(fx, home_acl::ADMIN_MESSAGE, relaunch.as_ref().err().map(String::as_str));
    }
    // The waiter exits with msiexec's own code (0 done, 3010 done with a
    // restart of Windows due); everything else failed.
    if decision.route == Route::Handoff {
        return match (fx.handoff)(args.get(1..).unwrap_or(&[])) {
            Ok(code) => (fx.exit)(code),
            Err(e) => finish(
                fx,
                fixed_line(Route::Handoff),
                Some(e.as_str()),
                failure_report(decision, elevated),
                elevated,
            ),
        };
    }
    let result = match decision.route {
        Route::OverlayDemo => tool(debug, "--overlay-demo", || (fx.overlay_demo)()),
        Route::CompanionSheet => tool(debug, "--companion-sheet", || {
            (fx.companion_sheet)(args.get(1..).unwrap_or(&[]))
        }),
        Route::UiDemo => tool(debug, "--ui-demo", || (fx.ui_demo)()),
        Route::MicTest => tool(debug, "--mic-test", || (fx.mic_test)()),
        // The panel and every CLI path `controller::run` parses. (Repair
        // and Handoff returned above: the helper and the waiter never reach
        // the ordinary result.)
        Route::Repair | Route::Handoff | Route::Panel | Route::Cli => (fx.controller)(args),
    };
    match result {
        Ok(()) => (fx.exit)(0),
        Err(e) => finish(
            fx,
            fixed_line(decision.route),
            Some(e.as_str()),
            failure_report(decision, elevated),
            elevated,
        ),
    }
}

/// A debug-builds-only demonstration tool; a release build refuses it with
/// one line (never a dialog).
fn tool(debug: bool, flag: &str, run: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    if debug {
        run()
    } else {
        Err(format!("{flag} is in debug builds only"))
    }
}

/// A failed or refused start, as `report` says: one line in a sink and a
/// code, or the message box for the interactive GUI.
fn finish(fx: &mut Effects, line: &str, detail: Option<&str>, report: Report, trusted_only: bool) -> i32 {
    match report {
        Report::Dialog => dialog(fx, line, detail),
        Report::Log(code) => {
            (fx.line)(line, detail, trusted_only);
            (fx.exit)(code)
        }
    }
}

/// The one message box, only ever reached from the interactive GUI start.
/// The person also sees why: the original error under the fixed sentence.
fn dialog(fx: &mut Effects, line: &str, detail: Option<&str>) -> i32 {
    (fx.dialog)(line, detail);
    (fx.exit)(EXIT_FAILED)
}

/// The token check, for real.
fn elevated_real() -> Result<bool, String> {
    #[cfg(windows)]
    {
        home_acl::is_elevated().map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

/// The unelevated relaunch, for real.
fn relaunch_real() -> Result<(), String> {
    #[cfg(windows)]
    {
        home_acl::relaunch_unelevated()
    }
    #[cfg(not(windows))]
    {
        home_acl::relaunch_unelevated()
    }
}

/// The elevated repair helper, for real: it takes no path or other argument
/// from anyone, so the parent's report is all the person sees.
fn repair_real() -> Result<(), String> {
    if std::env::args().skip(1).count() == 1 {
        home_acl::repair()
    } else {
        Err("Heffy's repair helper takes no arguments.".into())
    }
}

/// The update waiter, for real.
fn handoff_real(args: &[String]) -> Result<i32, String> {
    update::finish(args)
}

/// The panel and the CLI paths, for real.
fn controller_real(args: &[String]) -> Result<(), String> {
    controller::run(args)
}

/// Ends the process with the code, for real.
fn exit_real(code: i32) -> i32 {
    code
}

/// The real effects of [`start`].
fn real_effects() -> Effects<'static> {
    let line: &'static mut dyn FnMut(&str, Option<&str>, bool) =
        Box::leak(Box::new(|l: &str, d: Option<&str>, t: bool| diagnostic(l, d, t)));
    let dialog: &'static mut dyn FnMut(&str, Option<&str>) = Box::leak(Box::new(|l: &str, d: Option<&str>| {
        let text = match d {
            Some(d) => format!("{l}\r\n\r\n{d}"),
            None => l.to_string(),
        };
        ui::fatal(&text)
    }));
    Effects {
        harden: &harden,
        elevated: &elevated_real,
        relaunch: &relaunch_real,
        repair: &repair_real,
        handoff: &handoff_real,
        controller: &controller_real,
        overlay_demo: &overlay::demo,
        companion_sheet: &overlay::sheet,
        ui_demo: &ui::demo,
        mic_test: &audio::mic_test,
        dialog,
        line,
        exit: &exit_real,
    }
}

/// `WEBVIEW2_*` and `COREWEBVIEW2_*`, in any case (Windows names are).
fn is_webview2_env(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    n.starts_with("WEBVIEW2_") || n.starts_with("COREWEBVIEW2_")
}

/// `--script FILE` and `--out FILE`, and every path after
/// `--companion-sheet` (not its `--` options), made absolute against the folder the app was started
/// in, before [`harden`] moves the current folder to System32.
fn absolute_file_args(args: Vec<String>, cwd: Option<&std::path::Path>) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut file_next = false;
    let sheet = args.first().is_some_and(|a| a == "--companion-sheet");
    for (i, a) in args.into_iter().enumerate() {
        let path = std::path::Path::new(&a);
        if (file_next || (sheet && i > 0 && !a.starts_with("--")))
            && let Some(cwd) = cwd
            && path.is_relative()
        {
            out.push(cwd.join(path).to_string_lossy().into_owned());
        } else {
            out.push(a.clone());
        }
        file_next = matches!(a.as_str(), "--script" | "--out");
    }
    out
}

fn main() {
    crash_report::install_panic_hook();
    let started_in = std::env::current_dir().ok();
    let exe = std::env::current_exe().ok();
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let decision = decide(exe.as_deref(), &raw, cfg!(debug_assertions));
    // Paths the tools and tests take are made absolute against the folder
    // the app was started in, before `harden` moves it to System32.
    let args = absolute_file_args(raw, started_in.as_deref());
    let mut fx = real_effects();
    std::process::exit(start(decision, &args, cfg!(debug_assertions), &mut fx));
}

#[cfg(test)]
mod start_tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|a| a.to_string()).collect()
    }

    /// What one run of the production start recorded.
    struct Recorded {
        code: i32,
        /// The fixed lines written to the sinks.
        lines: Vec<String>,
        /// Whether the message box showed.
        dialog: bool,
    }

    /// The production decision and dispatch (`start`), with recording
    /// effects instead of the real ones.
    fn recorded(
        decision: Decision,
        args: &[String],
        debug: bool,
        elevated: bool,
        relaunch: Result<(), String>,
        handoff: Result<i32, String>,
    ) -> Recorded {
        let dialog = std::cell::Cell::new(false);
        let mut lines: Vec<String> = Vec::new();
        let mut dialog_call = |_: &str, _: Option<&str>| dialog.set(true);
        let mut line = |l: &str, _: Option<&str>, _: bool| lines.push(l.to_string());
        let exit = |code: i32| code;
        let mut fx = Effects {
            harden: &|| Ok(()),
            elevated: &|| Ok(elevated),
            relaunch: &|| relaunch.clone(),
            repair: &|| Ok(()),
            handoff: &|_| handoff.clone(),
            controller: &|_| Ok(()),
            overlay_demo: &|| Ok(()),
            companion_sheet: &|_| Ok(()),
            ui_demo: &|| Ok(()),
            mic_test: &|| Ok(()),
            dialog: &mut dialog_call,
            line: &mut line,
            exit: &exit,
        };
        let code = start(decision, args, debug, &mut fx);
        Recorded {
            code,
            lines,
            dialog: dialog.get(),
        }
    }

    /// [`recorded`] on the decision `decide` makes.
    fn run(exe: Option<&std::path::Path>, args: &[String], debug: bool, elevated: bool) -> Recorded {
        recorded(decide(exe, args, debug), args, debug, elevated, Ok(()), Ok(0))
    }

    #[test]
    fn only_the_interactive_gui_may_show_a_dialog() {
        for gui in [
            &[][..],
            &["--fake"],
            &["--no-brain"],
            &["--brain", "ws://127.0.0.1:8799/v1/session"],
            &["--fake", "--no-brain"],
        ] {
            let d = decide(None, &s(gui), true);
            assert_eq!(
                d,
                Decision {
                    kind: StartKind::InteractiveGui,
                    route: Route::Panel,
                    dialog: true
                },
                "{gui:?}"
            );
            assert_eq!(failure_report(d, false), Report::Dialog, "{gui:?}");
        }
        assert_eq!(
            decide(None, &s(&["--repair-home-access"]), true),
            Decision {
                kind: StartKind::Repair,
                route: Route::Repair,
                dialog: false
            }
        );
        assert_eq!(
            decide(None, &s(&["--finish-update", "--relaunch", "--wait-pid", "1"]), true),
            Decision {
                kind: StartKind::Handoff,
                route: Route::Handoff,
                dialog: false
            }
        );
        for cli in [
            &["--self-test"][..],
            &["--headless-test", "--script", "x.json"],
            &["--ui-demo"],
            &["--overlay-demo"],
            &["--mic-test"],
            &["--companion-sheet"],
            &["--brain"],
            &["unexpected"],
        ] {
            let d = decide(None, &s(cli), true);
            assert_ne!(d.kind, StartKind::InteractiveGui, "{cli:?}");
            assert!(!d.dialog, "{cli:?}");
            assert_eq!(failure_report(d, false), Report::Log(EXIT_FAILED), "{cli:?}");
            assert_eq!(failure_report(d, true), Report::Log(EXIT_ELEVATED), "{cli:?}");
        }
        assert_eq!(
            failure_report(decide(None, &s(&["--repair-home-access"]), true), true),
            Report::Log(EXIT_ELEVATED)
        );
        assert_ne!(EXIT_ELEVATED, EXIT_FAILED);
    }

    #[test]
    fn the_programs_identity_and_build_decide_with_the_arguments() {
        // heffy-handoff.exe is heffy.exe copied as the update waiter: even
        // bare, or with the panel's own flags, it is the waiter and never
        // the panel.
        let handoff = std::path::Path::new("heffy-handoff.exe");
        for args in [&[][..], &["--fake"], &["--brain", "ws://127.0.0.1:1/x"]] {
            let d = decide(Some(handoff), &s(args), true);
            assert_eq!(d.kind, StartKind::Handoff, "{args:?}");
            assert!(!d.dialog, "{args:?}");
            assert_eq!(d.route, Route::Handoff, "{args:?}");
        }
        // `--brain --self-test` names no URL, so it is the CLI: a failure
        // logs instead of boxing.
        let d = decide(None, &s(&["--brain", "--self-test"]), true);
        assert_eq!(d.kind, StartKind::Subcommand);
        assert_eq!(d.route, Route::Cli);
        assert!(!d.dialog);
        // A release build rejects the debug options: they are CLI paths, a
        // failure logs, it never boxes. (`--brain` and `--no-brain` are
        // refused by `controller::run`; the demonstration tools are refused
        // by the dispatch.)
        for (args, route) in [
            (&["--brain", "ws://127.0.0.1:1/x"][..], Route::Cli),
            (&["--no-brain"], Route::Cli),
            (&["--ui-demo"], Route::UiDemo),
            (&["--mic-test"], Route::MicTest),
            (&["--companion-sheet", "x"], Route::CompanionSheet),
        ] {
            let d = decide(None, &s(args), false);
            assert!(!d.dialog, "{args:?} must not get a dialog in a release build");
            assert_eq!(d.kind, StartKind::Subcommand, "{args:?}");
            assert_eq!(d.route, route, "{args:?}");
        }
        // `--fake` alone is a real start in a release build too (the Start
        // menu's check for a brain that answers).
        assert!(decide(None, &s(&["--fake"]), false).dialog);
        // The demonstration tools start by their first argument.
        assert_eq!(decide(None, &s(&["--ui-demo"]), true).route, Route::UiDemo);
        assert_eq!(
            decide(None, &s(&["--companion-sheet", "x"]), true).route,
            Route::CompanionSheet
        );
    }

    #[test]
    fn the_production_dispatch_never_dialogs_for_helpers() {
        let handoff = std::path::Path::new("heffy-handoff.exe");
        let waiter = s(&[
            "--finish-update",
            "--file",
            "Heffy-windows-x64.msi",
            "--version",
            "0.3.0",
            "--sha256",
            &"a".repeat(64),
            "--size",
            "1",
        ]);
        for (name, exe, args, elevated) in [
            (
                "bare heffy-handoff.exe",
                Some(handoff) as Option<&std::path::Path>,
                Vec::new(),
                false,
            ),
            (
                "heffy-handoff.exe with the panel's flags",
                Some(handoff),
                s(&["--fake"]),
                false,
            ),
            ("the waiter, unelevated", None, waiter.clone(), false),
            ("the waiter, elevated", None, waiter.clone(), true),
            ("the repair helper", None, s(&["--repair-home-access"]), true),
            ("--self-test elevated", None, s(&["--self-test"]), true),
            ("--headless-test", None, s(&["--headless-test", "--script", "x"]), false),
        ] {
            let r = run(exe, &args, false, elevated);
            assert!(!r.dialog, "{name} must never show a dialog");
            match name {
                "the waiter, elevated" | "--self-test elevated" => {
                    assert_eq!(r.code, EXIT_ELEVATED, "{name}");
                    assert_eq!(r.lines, vec![home_acl::ADMIN_MESSAGE.to_string()], "{name}");
                }
                "the repair helper" => assert_eq!(r.code, 0, "{name}"),
                _ => {
                    assert_eq!(r.code, 0, "{name}");
                    assert!(r.lines.is_empty(), "{name}: {:?}", r.lines);
                }
            }
        }
    }

    /// What one run of the production start recorded, with every helper
    /// effect failing.
    struct Failed {
        code: i32,
        /// The fixed lines, with the sink each went to (`true`: trusted).
        lines: Vec<(String, bool)>,
        dialog: bool,
    }

    /// The production start (`start`) with the harden step and the token
    /// check as given and every other effect failing: no route may reach a
    /// dialog, and each leaves exactly its fixed line and a code.
    fn failing(
        decision: Decision,
        args: &[String],
        debug: bool,
        harden: Result<(), String>,
        elevated: Result<bool, String>,
    ) -> Failed {
        let dialog = std::cell::Cell::new(false);
        let mut lines: Vec<(String, bool)> = Vec::new();
        let mut dialog_call = |_: &str, _: Option<&str>| dialog.set(true);
        let mut line = |l: &str, _: Option<&str>, t: bool| lines.push((l.to_string(), t));
        let mut fx = Effects {
            harden: &|| harden.clone(),
            elevated: &|| elevated.clone(),
            relaunch: &|| Err("no desktop".into()),
            repair: &boom,
            handoff: &|_| boomed(),
            controller: &|_| boom(),
            overlay_demo: &boom,
            companion_sheet: &|_| boom(),
            ui_demo: &boom,
            mic_test: &boom,
            dialog: &mut dialog_call,
            line: &mut line,
            exit: &|c| c,
        };
        let code = start(decision, args, debug, &mut fx);
        Failed {
            code,
            lines,
            dialog: dialog.get(),
        }
    }

    fn boom() -> Result<(), String> {
        Err("boom".into())
    }

    fn boomed() -> Result<i32, String> {
        Err("boom".into())
    }

    #[test]
    fn every_failing_helper_leaves_its_line_a_code_and_no_dialog() {
        let waiter = s(&[
            "--finish-update",
            "--file",
            "x.msi",
            "--version",
            "0.3.0",
            "--sha256",
            &"a".repeat(64),
            "--size",
            "1",
        ]);
        let ok = Ok(());
        let good = Ok(false);
        for (name, decision, args, debug, harden, elevated, line, code, trusted) in [
            (
                "the waiter",
                decide(None, &waiter, true),
                waiter.clone(),
                true,
                ok.clone(),
                good.clone(),
                fixed_line(Route::Handoff).to_string(),
                EXIT_FAILED,
                false,
            ),
            (
                "the repair helper without administrator rights",
                decide(None, &s(&["--repair-home-access"]), true),
                s(&["--repair-home-access"]),
                true,
                ok.clone(),
                good.clone(),
                fixed_line(Route::Repair).to_string(),
                EXIT_FAILED,
                false,
            ),
            (
                "the repair helper as administrator",
                decide(None, &s(&["--repair-home-access"]), true),
                s(&["--repair-home-access"]),
                true,
                ok.clone(),
                Ok(true),
                fixed_line(Route::Repair).to_string(),
                EXIT_FAILED,
                true,
            ),
            (
                "a CLI command",
                decide(None, &s(&["--self-test"]), true),
                s(&["--self-test"]),
                true,
                ok.clone(),
                good.clone(),
                fixed_line(Route::Cli).to_string(),
                EXIT_FAILED,
                false,
            ),
            (
                "a demonstration tool in a debug build",
                decide(None, &s(&["--ui-demo"]), true),
                s(&["--ui-demo"]),
                true,
                ok.clone(),
                good.clone(),
                fixed_line(Route::UiDemo).to_string(),
                EXIT_FAILED,
                false,
            ),
            (
                "a demonstration tool in a release build",
                decide(None, &s(&["--ui-demo"]), false),
                s(&["--ui-demo"]),
                false,
                ok.clone(),
                good.clone(),
                fixed_line(Route::UiDemo).to_string(),
                EXIT_FAILED,
                false,
            ),
            (
                "the waiter, before its token is checked",
                decide(None, &waiter, true),
                waiter.clone(),
                true,
                Err("unsafe".into()),
                good.clone(),
                HARDEN_FAILED.to_string(),
                EXIT_FAILED,
                true,
            ),
            (
                "a CLI command, when the token cannot be checked",
                decide(None, &s(&["--self-test"]), true),
                s(&["--self-test"]),
                true,
                ok.clone(),
                Err("cannot tell".into()),
                CHECK_FAILED.to_string(),
                EXIT_FAILED,
                true,
            ),
        ] {
            let r = failing(decision, &args, debug, harden, elevated);
            assert!(!r.dialog, "{name} must never show a dialog");
            assert_eq!(r.code, code, "{name}");
            assert_eq!(r.lines, vec![(line, trusted)], "{name}");
        }
        // The one dialog is the interactive GUI's, when its own start fails
        // before the panel can run.
        let gui = failing(
            decide(None, &s(&["--fake"]), true),
            &s(&["--fake"]),
            true,
            Err("unsafe".into()),
            good,
        );
        assert!(gui.dialog, "the GUI's failure is the dialog");
        assert_eq!(gui.code, EXIT_FAILED);
        assert!(gui.lines.is_empty());
    }

    #[test]
    fn an_elevated_gui_relaunches_unelevated_first_and_shows_a_message_only_if_that_fails() {
        // The decision: the GUI alone relaunches; helpers and CLI paths
        // report one line and leave.
        assert_eq!(elevated_report(decide(None, &s(&["--fake"]), true)), None);
        for kind in [
            decide(None, &s(&["--repair-home-access"]), true),
            decide(
                None,
                &s(&[
                    "--finish-update",
                    "--file",
                    "x.msi",
                    "--version",
                    "0.3.0",
                    "--sha256",
                    &"a".repeat(64),
                    "--size",
                    "1",
                ]),
                true,
            ),
            decide(None, &s(&["--self-test"]), true),
        ] {
            assert_eq!(elevated_report(kind), Some(Report::Log(EXIT_ELEVATED)), "{kind:?}");
        }
        assert_eq!(after_relaunch(Ok(())), ElevatedStep::Exit(0));
        assert_eq!(after_relaunch(Err("no explorer".into())), ElevatedStep::ShowMessage);
        // The production start with effects: a working relaunch exits
        // silently; only the failed one shows the message.
        let gui = decide(None, &s(&["--fake"]), true);
        let ok = recorded(gui, &s(&["--fake"]), true, true, Ok(()), Ok(0));
        assert_eq!(ok.code, 0);
        assert!(!ok.dialog, "a working relaunch shows nothing");
        assert!(ok.lines.is_empty());
        let failed = recorded(gui, &s(&["--fake"]), true, true, Err("no desktop".into()), Ok(0));
        assert_eq!(failed.code, EXIT_FAILED);
        assert!(failed.dialog, "the failed relaunch shows the message");
        assert!(
            failed.lines.is_empty(),
            "the fallback shows the message, it does not log one"
        );
    }

    #[test]
    fn the_dialog_tells_why_the_start_failed() {
        // The interactive GUI keeps the original error: the person sees the
        // fixed sentence and, under it, what actually happened.
        let shown: std::cell::RefCell<Vec<(String, Option<String>)>> = Default::default();
        let gui = decide(None, &s(&["--fake"]), true);
        // A failed start of the panel itself keeps the panel's error.
        {
            let mut fx = Effects {
                harden: &|| Ok(()),
                elevated: &|| Ok(false),
                relaunch: &boom,
                repair: &boom,
                handoff: &|_| boomed(),
                controller: &|_| Err("the panel could not be built".into()),
                overlay_demo: &boom,
                companion_sheet: &|_| boom(),
                ui_demo: &boom,
                mic_test: &boom,
                dialog: &mut |l: &str, d: Option<&str>| shown.borrow_mut().push((l.into(), d.map(String::from))),
                line: &mut |_: &str, _: Option<&str>, _: bool| {},
                exit: &|c| c,
            };
            assert_eq!(start(gui, &s(&["--fake"]), true, &mut fx), EXIT_FAILED);
        }
        // A failed unelevated relaunch keeps the relaunch's error, too.
        {
            let mut fx = Effects {
                harden: &|| Ok(()),
                elevated: &|| Ok(true),
                relaunch: &|| Err("no desktop".into()),
                repair: &boom,
                handoff: &|_| boomed(),
                controller: &|_| boom(),
                overlay_demo: &boom,
                companion_sheet: &|_| boom(),
                ui_demo: &boom,
                mic_test: &boom,
                dialog: &mut |l: &str, d: Option<&str>| shown.borrow_mut().push((l.into(), d.map(String::from))),
                line: &mut |_: &str, _: Option<&str>, _: bool| {},
                exit: &|c| c,
            };
            assert_eq!(start(gui, &s(&["--fake"]), true, &mut fx), EXIT_FAILED);
        }
        assert_eq!(
            shown.into_inner(),
            vec![
                (
                    "Heffy could not start.".to_string(),
                    Some("the panel could not be built".to_string())
                ),
                (home_acl::ADMIN_MESSAGE.to_string(), Some("no desktop".to_string())),
            ]
        );
    }

    #[test]
    fn the_waiter_keeps_msiexecs_own_success_codes_and_reports_failures() {
        let waiter = s(&[
            "--finish-update",
            "--file",
            "Heffy-windows-x64.msi",
            "--version",
            "0.3.0",
            "--sha256",
            &"a".repeat(64),
            "--size",
            "1",
        ]);
        let d = decide(None, &waiter, true);
        // msiexec done: the waiter ends with 0. Done with a restart of
        // Windows due: 3010 is still a success and stays the exit code.
        assert_eq!(recorded(d, &waiter, true, false, Ok(()), Ok(0)).code, 0);
        assert_eq!(
            recorded(d, &waiter, true, false, Ok(()), Ok(update::MSI_RESTART_DUE)).code,
            update::MSI_RESTART_DUE
        );
        // Failed (nothing staged, a refused check, msiexec failed): one
        // fixed line and a failing code of its own, never a dialog.
        let failed = recorded(d, &waiter, true, false, Ok(()), Err("gone".into()));
        assert_eq!(failed.code, EXIT_FAILED);
        assert_eq!(failed.lines, vec!["The update was not installed.".to_string()]);
        assert!(!failed.dialog);
    }

    #[cfg(windows)]
    #[test]
    fn the_trusted_sink_takes_one_line_and_refuses_a_planted_one() {
        let root = std::env::temp_dir().join(format!("heffy-trusted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // The test's own folders stand in for the chain here (they are
        // owned by this user or, elevated, by Administrators); the
        // production owner check itself is tested just below.
        let me = heffy_windows::trust::current_user_sid().unwrap();
        let ok = |sd: &heffy_windows::trust::Security| {
            sd.owner
                .as_deref()
                .is_some_and(|o| o == me || heffy_windows::trust::SYSTEM_SIDS.contains(&o))
        };
        // What a refusal was about: each part of the chain and its owner.
        let chain = || {
            let mut path = root.clone();
            let mut out = format!("this user is {me}");
            for part in ["", "Logs", "Heffy", "heffy.log"] {
                path = if part.is_empty() { path } else { path.join(part) };
                let state = match hold_dir(&path) {
                    Ok(f) => format!(
                        "{:?}, owner {:?}",
                        f.metadata().map(|m| m.file_type()),
                        heffy_windows::trust::file_security(&f).map(|(sd, _)| sd.owner)
                    ),
                    Err(e) => e.to_string(),
                };
                out += &format!("\n{}: {state}", path.display());
            }
            out
        };
        assert!(!trusted_line_in(
            std::path::Path::new(""),
            "never an empty Windows directory",
            &ok
        ));
        assert!(
            trusted_line_in(&root, "one test line", &ok),
            "the trusted sink takes one line; {}",
            chain()
        );
        let path = root.join("Logs").join("Heffy").join("heffy.log");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "heffy: one test line\r\n");
        assert!(
            trusted_line_in(&root, "a second test line", &ok),
            "lines append, nothing rotates"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "heffy: one test line\r\nheffy: a second test line\r\n"
        );
        // A planted directory in the file's name is never followed.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(!trusted_line_in(&root, "a third test line", &ok));
        assert!(std::fs::read_dir(&path).unwrap().next().is_none());
        std::fs::remove_dir(&path).unwrap();
        // A hard link is refused through its held handle: a name more than
        // one means the file can be changed from somewhere else.
        let other = root.join("other.log");
        std::fs::write(&other, b"").unwrap();
        let mklink = |kind: &str, from: &std::path::Path, to: &std::path::Path| {
            std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", kind])
                .arg(from)
                .arg(to)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };
        assert!(
            mklink("/H", &path, &other),
            "the hard link can be made in the same volume"
        );
        assert!(!trusted_line_in(&root, "a hard-linked file", &ok));
        std::fs::remove_file(&path).unwrap();
        // A symbolic link (a reparse point) as the file is refused too, when
        // this account may make one at all (that takes a privilege Medium
        // integrity does not grant).
        if mklink("", &path, &other) {
            assert!(!trusted_line_in(&root, "a linked file", &ok));
            assert_eq!(
                std::fs::read_to_string(&other).unwrap(),
                "",
                "nothing written through the link"
            );
            std::fs::remove_file(&path).unwrap();
        }
        // A junction in the chain points elsewhere: never followed, nothing
        // written on the other side.
        let away = root.join("away");
        std::fs::create_dir_all(&away).unwrap();
        std::fs::create_dir(root.join("Logs")).ok();
        std::fs::remove_dir(root.join("Logs").join("Heffy")).ok();
        assert!(mklink("/J", &root.join("Logs").join("Heffy"), &away));
        assert!(!trusted_line_in(&root, "through a junction", &ok));
        assert!(
            std::fs::read_dir(&away).unwrap().next().is_none(),
            "the junction stayed closed"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn only_administrators_own_the_trusted_chain() {
        // A real DACL, even an empty one, is fine for the owner check.
        let sd = |owner: &str| heffy_windows::trust::Security {
            owner: Some(owner.into()),
            dacl: Some(Vec::new()),
        };
        for owner in heffy_windows::trust::SYSTEM_SIDS {
            assert!(admin_owner(&sd(owner)), "{owner} owns the trusted chain");
        }
        assert!(!admin_owner(&sd("S-1-5-21-123")), "a user does not");
        assert!(!admin_owner(&heffy_windows::trust::Security {
            owner: None,
            dacl: Some(Vec::new())
        }));
        // A NULL DACL grants everyone everything: refused even when the
        // owner is one of the trusted accounts.
        let null_dacl = |owner: Option<&str>| heffy_windows::trust::Security {
            owner: owner.map(str::to_string),
            dacl: None,
        };
        for owner in heffy_windows::trust::SYSTEM_SIDS {
            assert!(
                !admin_owner(&null_dacl(Some(owner))),
                "a NULL DACL proves nothing, not even for {owner}"
            );
        }
        assert!(!admin_owner(&null_dacl(None)));
    }

    /// A directory of the trusted sink is held by an open that takes part
    /// in share checks and shares no delete, so it cannot be renamed or
    /// replaced while the sink is writing through its held handles.
    #[cfg(windows)]
    #[test]
    fn a_held_directory_of_the_trusted_sink_cannot_be_renamed_while_the_handle_is_held() {
        let root = std::env::temp_dir().join(format!("heffy-held-dir-{}", std::process::id()));
        let dir = root.join("Heffy");
        std::fs::create_dir_all(&dir).unwrap();
        let held = hold_dir(&dir).expect("the trusted sink opens its directories with a share-checked access");
        let moved = root.join("Heffy-away");
        assert!(
            std::fs::rename(&dir, &moved).is_err(),
            "a rename must fail while the trusted sink holds the directory open"
        );
        drop(held);
        std::fs::rename(&dir, &moved).expect("the rename works again once the handle is closed");
        std::fs::rename(&moved, &dir).unwrap();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn no_helper_or_cli_entry_point_can_reach_a_message_box() {
        // The one message box is ui::fatal (ui/win.rs); no helper, waiter,
        // brain host or CLI entry point contains or reaches one.
        let box_call = concat!("Message", "Box");
        for (name, source) in [
            ("main.rs", include_str!("main.rs")),
            ("home_acl.rs", include_str!("home_acl.rs")),
            ("update/mod.rs", include_str!("update/mod.rs")),
            ("brainhost.rs", include_str!("brainhost.rs")),
            ("clients/windows/src/main.rs", include_str!("../../windows/src/main.rs")),
            ("clients/windows/src/lib.rs", include_str!("../../windows/src/lib.rs")),
            (
                "clients/windows/src/agent.rs",
                include_str!("../../windows/src/agent.rs"),
            ),
            (
                "clients/windows/src/brain.rs",
                include_str!("../../windows/src/brain.rs"),
            ),
        ] {
            assert!(!source.contains(box_call), "{name} must not show a message box");
        }
        let win = include_str!("ui/win.rs");
        assert_eq!(win.matches(box_call).count(), 1, "ui::fatal is the only message box");
        // The one call to it sits in the real dialog effect, and the
        // dispatch reaches it only through `Report::Dialog`, which only the
        // interactive GUI start gets. Working-tree line endings vary;
        // compare on one ending.
        let main = include_str!("main.rs").replace("\r\n", "\n");
        let dialog_call = concat!("ui::", "fatal(");
        assert_eq!(main.matches(dialog_call).count(), 1, "one guarded call");
        // The pattern is a string so its closing brace cannot sit in an
        // `assert!`'s expression.
        let leak = "Box::leak(Box::new(|l: &str, d: Option<&str>| {".to_string();
        assert!(main.contains(&leak));
        // The dialog path exists exactly once, in `finish`'s Dialog arm.
        // (The pattern is split so this source line cannot match itself.)
        assert_eq!(
            main.matches(concat!("Report::Dialog => dialog(fx, ", "line, detail),"))
                .count(),
            1
        );
    }
}

#[cfg(test)]
mod harden_tests {
    /// S11f: the program the checks call the app is the one this crate builds.
    #[test]
    fn the_app_is_built_as_heffy_exe() {
        assert_eq!(env!("CARGO_BIN_NAME"), "heffy");
        let exe = r"C:\Program Files\Heffy\bin\heffy.exe";
        assert!(heffy_windows::winlist::is_own_image(exe, exe));
        assert!(heffy_windows::winlist::same_program(exe, exe));
    }

    #[cfg(windows)]
    #[test]
    fn file_arguments_keep_pointing_where_they_did() {
        let s = |v: &[&str]| v.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let cwd = std::path::Path::new(r"D:\work");
        assert_eq!(
            super::absolute_file_args(
                s(&[
                    "--headless-test",
                    "--script",
                    "t.json",
                    "--out",
                    r"C:\o.json",
                    "--brain",
                    "x"
                ]),
                Some(cwd)
            ),
            s(&[
                "--headless-test",
                "--script",
                r"D:\work\t.json",
                "--out",
                r"C:\o.json",
                "--brain",
                "x"
            ])
        );
        assert_eq!(
            super::absolute_file_args(s(&["--script", "t.json"]), None),
            s(&["--script", "t.json"])
        );
        // The sheet's folder and asset files, all of them.
        assert_eq!(
            super::absolute_file_args(s(&["--companion-sheet", "out", "v2.json", r"C:\m.json"]), Some(cwd)),
            s(&["--companion-sheet", r"D:\work\out", r"D:\work\v2.json", r"C:\m.json"])
        );
        assert_eq!(
            super::absolute_file_args(s(&["--companion-sheet", "out", "--pills"]), Some(cwd)),
            s(&["--companion-sheet", r"D:\work\out", "--pills"])
        );
    }

    #[test]
    fn webview2_variables_are_dropped() {
        for n in [
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
            "webview2_browser_executable_folder",
            "WEBVIEW2_USER_DATA_FOLDER",
            "WEBVIEW2_RELEASE_CHANNEL_PREFERENCE",
            "WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER",
            "COREWEBVIEW2_X",
        ] {
            assert!(super::is_webview2_env(n), "{n}");
        }
        for n in ["PATH", "LOCALAPPDATA", "HEFFY_DEVTOOLS", "MY_WEBVIEW2_NOTE"] {
            assert!(!super::is_webview2_env(n), "{n}");
        }
    }
}
