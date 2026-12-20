//! "Export diagnostics" (Settings > About, issue #6): one zip the person
//! chooses a place for, written by the brain's own export command.
//!
//! The Save-as dialog and the brain's one-shot subprocess run on this
//! module's own thread, so the UI thread only sees the result
//! (`Internal::Diag`). What the app adds to the bundle is facts only — its
//! version, the Windows build, the processor's architecture, how this copy
//! is installed and what the last update check found — never a key, a token
//! or a path into the person's files. The brain's export redacts settings
//! and logs by itself (`heffy diagnostics export`, the C4 bundle); the
//! app's facts ride in through `HEFFY_APP_FACTS` and the brain redacts them
//! once more before it writes `facts.json`. The subprocess runs the way
//! `heffy-brain.cmd` starts the brain: the brain's own Python, isolated,
//! no owner token, no model key, no `HEFFY_*` setting of this app.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use serde_json::{Value, json};

use crate::contracts::UpdateView;
use crate::controller::ports::{DiagPort, Internal, Wake};

/// Where the app's facts ride to the brain's export, as one JSON object.
pub const APP_FACTS_ENV: &str = "HEFFY_APP_FACTS";

/// No console window for the helper, as the speech and update helpers do.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The export finished. `path` set: saved there. `error` set: it failed.
/// Both empty: the person closed the Save-as dialog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiagDone {
    pub path: Option<PathBuf>,
    pub error: Option<String>,
}

/// The non-secret facts of this app, for the bundle's `facts.json`. The
/// brain adds its own (the brain's version, Python, OS) beside them.
pub fn app_facts(version: &str, installed: bool, update: Option<&UpdateView>) -> Value {
    json!({
        "app": {
            "version": version,
            "windows_build": windows_build(),
            "arch": std::env::consts::ARCH,
            "install_mode": if installed { "installed" } else { "development" },
            "update": update_facts(update),
        }
    })
}

/// What the last update check found, as structured facts only (026-L6
/// fix round 1): never its free-form message, which can carry updater
/// errors and local paths. The persisted `update-result.json` already
/// rides in the bundle as its own redacted entry when present.
fn update_facts(update: Option<&UpdateView>) -> Value {
    match update {
        Some(u) if !u.phase.is_empty() || u.last_check > 0.0 => json!({
            "status": u.phase,
            "error": u.error,
            "version": u.version,
            "last_check": u.last_check,
            "refusal_code": u.refusal_code,
        }),
        _ => Value::Null,
    }
}

/// Windows' own version line ("10.0.26100.4652"), from the registry's
/// `CurrentVersion` key, or an empty string when the build cannot be read
/// (the bundle just says nothing about the build then).
#[cfg(windows)]
fn windows_build() -> String {
    let sub = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    let build = reg_string(sub, "CurrentBuild");
    if build.is_empty() {
        return String::new();
    }
    build_line(&build, reg_dword(sub, "UBR"))
}

/// The version line from `CurrentBuild` and the DWORD patch revision `UBR`.
fn build_line(build: &str, ubr: Option<u32>) -> String {
    match ubr {
        Some(n) => format!("10.0.{build}.{n}"),
        None => format!("10.0.{build}"),
    }
}

#[cfg(windows)]
fn reg_string(sub: &str, value: &str) -> String {
    // Follows the read in `autostart.rs`: a wide value, up to a line.
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::PCWSTR;
    let wide = |v: &str| -> Vec<u16> { v.encode_utf16().chain(std::iter::once(0)).collect() };
    let key: Vec<u16> = wide(sub);
    let name: Vec<u16> = wide(value);
    let mut buf = [0u16; 256];
    let mut size = (buf.len() as u32) * 2;
    let ok = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as _),
            Some(&mut size),
        )
    };
    if ok.is_ok() {
        let len = (size as usize / 2).min(buf.len());
        String::from_utf16_lossy(&buf[..len]).trim_end_matches('\0').to_string()
    } else {
        String::new()
    }
}

/// A DWORD value from the registry (`UBR` is one, not a string).
#[cfg(windows)]
fn reg_dword(sub: &str, value: &str) -> Option<u32> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::PCWSTR;
    let wide = |v: &str| -> Vec<u16> { v.encode_utf16().chain(std::iter::once(0)).collect() };
    let key: Vec<u16> = wide(sub);
    let name: Vec<u16> = wide(value);
    let mut data = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as _),
            Some(&mut size),
        )
    };
    ok.is_ok().then_some(data)
}

#[cfg(not(windows))]
fn windows_build() -> String {
    String::new()
}

/// The default file name the Save-as dialog suggests, from `stamp`
/// (`local_stamp()`'s output).
pub fn default_file_name(stamp: &str) -> String {
    format!("heffy-diagnostics-{stamp}.zip")
}

/// A local `YYYYMMDD-HHMM` stamp from this moment.
#[cfg(windows)]
pub fn local_stamp() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute
    )
}

#[cfg(not(windows))]
pub fn local_stamp() -> String {
    String::new()
}

/// How the export runs: the brain's Python (`-I -B -u -X utf8 -m
/// heffy.cli`) or the developer's (`-B -u -X utf8 -m heffy.cli`). The
/// `heffy` console script is refused: the app's exe is not an export.
pub fn launcher(exe: &Path) -> Result<crate::brainhost::Launcher, String> {
    let l = crate::brainhost::Launcher::find_checked(exe)?;
    let takes_cli_args = l
        .prefix
        .iter()
        .rev()
        .take(2)
        .eq(["heffy.cli".to_string(), "-m".to_string()].iter().rev());
    if takes_cli_args {
        Ok(l)
    } else {
        Err("Heffy's export needs the brain's Python next to the app; reinstall Heffy to export diagnostics.".into())
    }
}

/// The export command for `launcher`: `diagnostics export --out <dest>`,
/// with the app's facts in the environment and the brain's isolated
/// environment otherwise (no owner token, no model key, no proxy). The
/// child starts with no inherited environment at all (`env_clear`): only
/// the allowlisted entries below reach it.
pub fn command_for(launcher: &crate::brainhost::Launcher, dest: &Path, facts: &Value) -> Command {
    let mut cmd = Command::new(&launcher.program);
    cmd.env_clear()
        .args(&launcher.prefix)
        .args(["diagnostics", "export", "--out"])
        .arg(dest);
    for (k, v) in export_env(std::env::vars_os(), facts) {
        cmd.env(k, v);
    }
    cmd
}

/// The subprocess environment: the app's, cut to the variables the brain
/// and its helpers get (`brainhost::helper_env`), plus the app's facts.
fn export_env(
    base: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
    facts: &Value,
) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let system = heffy_windows::win::system_dirs();
    let mut env = crate::brainhost::helper_env(base, &system);
    if let Ok(text) = serde_json::to_string(facts) {
        env.push((APP_FACTS_ENV.into(), text.into()));
    }
    env
}

/// One export, synchronously. Returns where the zip was written.
pub fn run(launcher: &crate::brainhost::Launcher, dest: &Path, facts: &Value) -> Result<PathBuf, String> {
    run_with_env(launcher, dest, facts, &[])
}

/// [`run`], with extra environment entries (tests pin their own data
/// folders here, so no test touches the person's real ones).
pub fn run_with_env(
    launcher: &crate::brainhost::Launcher,
    dest: &Path,
    facts: &Value,
    extra_env: &[(String, String)],
) -> Result<PathBuf, String> {
    let mut cmd = command_for(launcher, dest, facts);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    // The same pinning and no-console-window flags as the speech and
    // update helpers: the checked program's handles stay held through
    // process creation, so it cannot be swapped between check and spawn.
    let _held = launcher
        .pin()
        .map_err(|e| format!("Heffy could not check its export program: {e}"))?;
    let (child, _job) = heffy_windows::brain::spawn_contained(&mut cmd, CREATE_NO_WINDOW)
        .map_err(|e| format!("Heffy could not start its export: {e}"))?;
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Heffy's export did not finish: {e}"))?;
    if !out.status.success() {
        let line = String::from_utf8_lossy(&out.stderr);
        let why = line.lines().last().unwrap_or("").trim();
        return Err(format!(
            "Heffy's export stopped (exit code {}){}",
            out.status.code().unwrap_or(1),
            if why.is_empty() {
                String::new()
            } else {
                format!(": {why}")
            }
        ));
    }
    if !dest.is_file() {
        return Err("Heffy's export finished but wrote no file.".into());
    }
    Ok(dest.to_path_buf())
}

/// A free default file name in `folder`: `name` itself when it is not
/// taken, else `<stem>-2<ext>`, `<stem>-3<ext>`, ... (the brain's export
/// never overwrites an existing file, so the dialog starts on a free name).
pub fn free_default_name(folder: &Path, name: &str) -> String {
    if !folder.join(name).exists() {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 2..1000 {
        let candidate = format!("{stem}-{n}{ext}");
        if !folder.join(&candidate).exists() {
            return candidate;
        }
    }
    name.to_string()
}

/// Explicit dismissal of the Save-as window (HRESULT_FROM_WIN32(
/// ERROR_CANCELLED 1223)), never any other COM failure.
fn is_cancelled_code(code: i32) -> bool {
    code as u32 == 0x8007_04C7
}

/// The Save-as dialog (Windows, a zip in Downloads to start with).
/// `Ok(None)`: the person explicitly cancelled. `Err`: the dialog could
/// not be prepared, protected or shown, or its result could not be read.
#[cfg(windows)]
pub fn choose_dest(default_name: &str) -> Result<Option<PathBuf>, String> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

    unsafe {
        // A fresh thread of this app: the apartment mode is ours to pick.
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr.is_err() {
            return Err(format!(
                "Heffy could not prepare the Save-as window: {}",
                windows::core::Error::from(hr)
            ));
        }
        let done = choose_dest_inner(default_name);
        CoUninitialize();
        done
    }
}

/// The Save-as dialog itself, with COM already initialized on this thread.
#[cfg(windows)]
fn choose_dest_inner(default_name: &str) -> Result<Option<PathBuf>, String> {
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::Win32::UI::Shell::{
        FOS_DEFAULTNOMINIMODE, FOS_FORCEFILESYSTEM, FileSaveDialog, IFileDialogEvents, IFileSaveDialog, IShellItem,
    };
    use windows::core::HSTRING;

    let dialog: IFileSaveDialog = unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL) }
        .map_err(|e| format!("Heffy could not open the Save-as window: {e}"))?;
    let mut options =
        unsafe { dialog.GetOptions() }.map_err(|e| format!("Heffy could not open the Save-as window: {e}"))?;
    options |= FOS_FORCEFILESYSTEM | FOS_DEFAULTNOMINIMODE;
    unsafe { dialog.SetOptions(options) }.map_err(|e| format!("Heffy could not open the Save-as window: {e}"))?;
    let downloads = downloads_dir();
    let name = match &downloads {
        Some(dir) => free_default_name(dir, default_name),
        None => default_name.to_string(),
    };
    unsafe { dialog.SetFileName(&HSTRING::from(name.as_str())) }
        .map_err(|e| format!("Heffy could not open the Save-as window: {e}"))?;
    unsafe { dialog.SetDefaultExtension(&HSTRING::from("zip")) }
        .map_err(|e| format!("Heffy could not open the Save-as window: {e}"))?;
    if let Some(dir) = &downloads
        && let Some(item) = downloads_item(dir)
    {
        let _ = unsafe { dialog.SetFolder(&item) };
    }
    // The export writes a new file only (C4's create-only write): the
    // dialog refuses an existing name itself, so the person picks a free
    // one right there without losing the export.
    let events: IFileDialogEvents = NoOverwrite.into();
    let cookie =
        unsafe { dialog.Advise(&events) }.map_err(|e| format!("Heffy could not watch the Save-as window: {e}"))?;
    let result = (|| -> Result<Option<PathBuf>, String> {
        let shield = DialogShield::install().map_err(|e| format!("Heffy could not protect the Save-as window: {e}"))?;
        // The Settings window owns the dialog: it stays in front of it
        // rather than opening behind it.
        let owner = settings_hwnd().map(|h| windows::Win32::Foundation::HWND(h as *mut _));
        let show = unsafe { dialog.Show(owner) };
        // The dialog is gone (or closing): stop hiding it from capture and
        // forget its handle in the shield.
        drop(shield);
        match show {
            Ok(()) => {}
            Err(e) if is_cancelled_code(e.code().0) => return Ok(None),
            Err(e) => return Err(format!("Heffy could not show the Save-as window: {e}")),
        }
        let item: IShellItem =
            unsafe { dialog.GetResult() }.map_err(|e| format!("Heffy could not read the Save-as result: {e}"))?;
        let path =
            unsafe { item_path(&item) }.map_err(|e| format!("Heffy could not read the chosen file name: {e}"))?;
        if path.as_os_str().is_empty() {
            return Err("The Save-as window returned no file name.".into());
        }
        Ok(Some(with_zip_extension(path)))
    })();
    let _ = unsafe { dialog.Unadvise(cookie) };
    result
}

#[cfg(windows)]
fn with_zip_extension(mut p: PathBuf) -> PathBuf {
    if p.extension().is_none() {
        p.set_extension("zip");
    }
    p
}

/// Copies Shell-allocated `raw` into a String and frees it with
/// `CoTaskMemFree` (both `GetDisplayName`, `GetFileName` and
/// `SHGetKnownFolderPath` allocate with the COM task allocator).
#[cfg(windows)]
unsafe fn take_pwstr(raw: windows::core::PWSTR) -> String {
    use windows::Win32::System::Com::CoTaskMemFree;
    let ptr = raw.0;
    let text = unsafe { raw.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(ptr as *const _)) };
    text
}

#[cfg(windows)]
unsafe fn item_path(item: &windows::Win32::UI::Shell::IShellItem) -> windows::core::Result<PathBuf> {
    use windows::Win32::UI::Shell::SIGDN_FILESYSPATH;
    let raw = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }?;
    let text = unsafe { take_pwstr(raw) };
    Ok(PathBuf::from(text.trim_end_matches('\0')))
}

/// The path the Save-as dialog currently names (folder + file name + the
/// `.zip` it will add), for the create-only check in `OnFileOk`.
#[cfg(windows)]
unsafe fn dialog_path(dialog: &windows::Win32::UI::Shell::IFileDialog) -> windows::core::Result<PathBuf> {
    let folder = unsafe { dialog.GetFolder() }?;
    let mut path = unsafe { item_path(&folder) }?;
    let raw = unsafe { dialog.GetFileName() }?;
    let name = unsafe { take_pwstr(raw) };
    path.push(name.trim_end_matches('\0'));
    Ok(with_zip_extension(path))
}

/// The Save-as dialog's own check before it closes: an existing file is
/// refused inside the dialog (the bundle's write never replaces one).
#[cfg(windows)]
#[windows::core::implement(windows::Win32::UI::Shell::IFileDialogEvents)]
struct NoOverwrite;

#[cfg(windows)]
impl windows::Win32::UI::Shell::IFileDialogEvents_Impl for NoOverwrite_Impl {
    fn OnFileOk(&self, pfd: windows::core::Ref<windows::Win32::UI::Shell::IFileDialog>) -> windows::core::Result<()> {
        let pfd = pfd.ok()?;
        let path = unsafe { dialog_path(pfd) }
            .map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        if path.exists() {
            // HRESULT_FROM_WIN32(ERROR_FILE_EXISTS=80): stay open.
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0x8007_0050u32 as i32,
            )));
        }
        Ok(())
    }
    fn OnFolderChanging(
        &self,
        _pfd: windows::core::Ref<windows::Win32::UI::Shell::IFileDialog>,
        _psifolder: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnFolderChange(
        &self,
        _pfd: windows::core::Ref<windows::Win32::UI::Shell::IFileDialog>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnSelectionChange(
        &self,
        _pfd: windows::core::Ref<windows::Win32::UI::Shell::IFileDialog>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _pfd: windows::core::Ref<windows::Win32::UI::Shell::IFileDialog>,
        _psi: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows::core::Result<windows::Win32::UI::Shell::FDE_SHAREVIOLATION_RESPONSE> {
        Ok(windows::Win32::UI::Shell::FDESVR_DEFAULT)
    }
    fn OnTypeChange(
        &self,
        _pfd: windows::core::Ref<windows::Win32::UI::Shell::IFileDialog>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnOverwrite(
        &self,
        _pfd: windows::core::Ref<windows::Win32::UI::Shell::IFileDialog>,
        _psi: windows::core::Ref<windows::Win32::UI::Shell::IShellItem>,
    ) -> windows::core::Result<windows::Win32::UI::Shell::FDE_OVERWRITE_RESPONSE> {
        Ok(windows::Win32::UI::Shell::FDEOR_REFUSE)
    }
}

#[cfg(windows)]
fn downloads_dir() -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Downloads, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath};
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Downloads, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let text = take_pwstr(raw);
        let path = PathBuf::from(text.trim_end_matches('\0'));
        path.is_dir().then_some(path)
    }
}

#[cfg(windows)]
fn downloads_item(dir: &Path) -> Option<windows::Win32::UI::Shell::IShellItem> {
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName};
    use windows::core::HSTRING;
    unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(dir.as_os_str()), None).ok() }
}

/// The Settings window's HWND (the dialog's owner), only when it belongs
/// to this process.
#[cfg(windows)]
fn settings_hwnd() -> Option<isize> {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};
    use windows::core::PCWSTR;
    let class: Vec<u16> = "HeffyWindow".encode_utf16().chain(std::iter::once(0)).collect();
    let title: Vec<u16> = crate::ui::page::PageKind::Settings
        .title()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hwnd = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR(title.as_ptr())) }.ok()?;
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (pid == std::process::id()).then_some(hwnd.0 as isize)
}

/// The dialog windows the Save-as hook saw, for this thread only.
#[cfg(windows)]
static DIALOG_WINDOWS: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

/// The window a CBT hook notification names when it matters here: only
/// `HCBT_ACTIVATE` is the Save-as dialog about to be shown, and its HWND is
/// `wParam`. The hook's code is the first argument, never a window handle.
#[cfg(windows)]
fn hook_activation(code: i32, wp: windows::Win32::Foundation::WPARAM) -> Option<windows::Win32::Foundation::HWND> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::HCBT_ACTIVATE;
    (code == HCBT_ACTIVATE as i32 && wp.0 != 0).then_some(HWND(wp.0 as *mut _))
}

/// Watches this thread's window creation: the Save-as dialog is one of
/// Heffy's windows while it shows, so the capture shield hides it from
/// every model frame for its whole lifetime (and holds a frame already
/// being taken). `#32770` is the common dialog's window class.
#[cfg(windows)]
unsafe extern "system" fn dialog_hook(
    code: i32,
    wp: windows::Win32::Foundation::WPARAM,
    lp: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetClassNameW, GetWindowThreadProcessId};
    if let Some(hwnd) = hook_activation(code, wp) {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        let mut class = [0u16; 16];
        let n = unsafe { GetClassNameW(hwnd, &mut class) };
        let is_dialog = n == 6 && String::from_utf16_lossy(&class[..6]) == "#32770";
        let top = unsafe { GetAncestor(hwnd, GA_ROOT) } == hwnd;
        if pid == std::process::id() && is_dialog && top {
            let key = hwnd.0 as isize;
            let mut list = DIALOG_WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
            if !list.contains(&key) {
                list.push(key);
                drop(list);
                // Outside a grab it is tracked as Heffy's window; a grab
                // already in progress hides it at once and holds its frame.
                let _ = crate::ui::shield::set_affinity(hwnd, false);
            }
        }
    }
    unsafe { windows::Win32::UI::WindowsAndMessaging::CallNextHookEx(None, code, wp, lp) }
}

/// Keeps the Save-as dialog's capture-shield tracking alive until it ends.
#[cfg(windows)]
struct DialogShield(windows::Win32::UI::WindowsAndMessaging::HHOOK);

#[cfg(windows)]
impl DialogShield {
    fn install() -> Result<DialogShield, String> {
        use windows::Win32::Foundation::HINSTANCE;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::System::Threading::GetCurrentThreadId;
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowsHookExW, WH_CBT};
        {
            let mut list = DIALOG_WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
            list.clear();
        }
        let module = unsafe { GetModuleHandleW(None) }.ok().map(|m| HINSTANCE(m.0));
        let hook = unsafe { SetWindowsHookExW(WH_CBT, Some(dialog_hook), module, GetCurrentThreadId()) }
            .map_err(|e| format!("the capture shield hook did not start: {e}"))?;
        Ok(DialogShield(hook))
    }
}

#[cfg(windows)]
impl Drop for DialogShield {
    fn drop(&mut self) {
        use windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx;
        unsafe {
            let _ = UnhookWindowsHookEx(self.0);
        }
        let list = {
            let mut l = DIALOG_WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *l)
        };
        for h in list {
            crate::ui::shield::forget(h);
        }
    }
}

#[cfg(not(windows))]
pub fn choose_dest(_default_name: &str) -> Result<Option<PathBuf>, String> {
    Ok(None)
}

/// The port's real worker. One export at a time: a second click while one
/// runs is dropped (the page keeps the button busy anyway).
pub struct Worker {
    exe: PathBuf,
    internal: Sender<Internal>,
    wake: Wake,
    busy: Arc<AtomicBool>,
}

impl Worker {
    pub fn new(exe: PathBuf, internal: Sender<Internal>, wake: Wake) -> Worker {
        Worker {
            exe,
            internal,
            wake,
            busy: Arc::new(AtomicBool::new(false)),
        }
    }

    /// The helper thread did not start: never leave the About row stuck in
    /// "exporting"; report the failure like any other export error.
    fn report_start_failure(&self, e: &std::io::Error) {
        self.busy.store(false, Ordering::SeqCst);
        let _ = self.internal.send(Internal::Diag(DiagDone {
            path: None,
            error: Some(format!("Heffy could not start the diagnostics export: {e}")),
        }));
        (self.wake)();
    }
}

impl DiagPort for Worker {
    fn export(&self, facts: Value) {
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let state = WorkerState {
            exe: self.exe.clone(),
            internal: self.internal.clone(),
            wake: self.wake.clone(),
            busy: self.busy.clone(),
        };
        if let Err(e) = std::thread::Builder::new().name("diag-export".into()).spawn(move || {
            let done = export_once(&state.exe, facts);
            state.busy.store(false, Ordering::SeqCst);
            let _ = state.internal.send(Internal::Diag(done));
            (state.wake)();
        }) {
            self.report_start_failure(&e);
        }
    }
}

struct WorkerState {
    exe: PathBuf,
    internal: Sender<Internal>,
    wake: Wake,
    busy: Arc<AtomicBool>,
}

/// One dialog, one export, one report.
fn export_once(exe: &Path, facts: Value) -> DiagDone {
    let l = match launcher(exe) {
        Ok(l) => l,
        Err(e) => {
            return DiagDone {
                path: None,
                error: Some(e),
            };
        }
    };
    let dest = match choose_dest(&default_file_name(&local_stamp())) {
        Ok(Some(p)) => p,
        // Explicit cancellation only: the dialog closed and nothing happened.
        Ok(None) => return DiagDone::default(),
        Err(e) => {
            return DiagDone {
                path: None,
                error: Some(e),
            };
        }
    };
    match run(&l, &dest, &facts) {
        Ok(p) => DiagDone {
            path: Some(p),
            error: None,
        },
        Err(e) => DiagDone {
            path: None,
            error: Some(e),
        },
    }
}

/// The port for the real app (`ports_in`).
pub fn worker(exe: &Path, internal: Sender<Internal>, wake: Wake) -> Box<dyn DiagPort> {
    Box::new(Worker::new(exe.to_path_buf(), internal, wake))
}

#[cfg(test)]
mod tests;
