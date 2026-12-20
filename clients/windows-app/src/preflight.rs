//! Installer/first-run preflight: the stable reason codes shared with the
//! doctor (`src/heffy/preflight_codes.py`).
//!
//! When Heffy cannot run on a PC, the person sees one plain sentence that
//! says what is wrong and one action to fix it, never a raw installer number
//! or API error. The same codes are in the structured `heffy-cli doctor
//! --json` report (`tests/test_preflight_codes.py` parses this file and fails
//! if the two lists drift apart).
//!
//! Every check takes a `Facts` value, so the whole table is tested offline
//! with a fake environment and without reading this PC's files or registry.
//! Only `inspect_app()` reads live values, and only for the codes that can
//! stop the desktop app. `heffy_running_blocks_upgrade`,
//! `old_version_blocks_upgrade` and `uac_declined` are installer/upgrade
//! conditions; the app does not fail on them (a second launch opens the
//! running app's panel, and an upgrade is the installer's job). In the
//! update waiter `uac_declined` comes from the elevated launch result itself
//! (`ShellExecuteExW` failing with `ERROR_CANCELLED` 1223), never from an
//! MSI exit code; a staged downgrade refused by the signed verifier is
//! `old_version_blocks_upgrade`; both are persisted for the app UI, which
//! shows the sentence and action. `heffy_running_blocks_upgrade` remains an
//! explicit deferral until the MSI itself is tested.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Minimum Windows build: Windows 10 1703, build 15063. Windows 11 also
/// reports major version 10 with a build of 22000 or later.
///
/// Derived from the Windows APIs the shipped binary itself imports, not from
/// a wish list: `GetDpiForWindow`, `GetSystemMetricsForDpi`,
/// `GetDpiForMonitor` and `AdjustWindowRectExForDpi` need Windows 10 1607
/// (build 14393), and `SetProcessDpiAwarenessContext` needs Windows 10 1703
/// (build 15063). On an older build Windows refuses to load `heffy.exe` at
/// all, before this gate could ever run; a source test below fails if the
/// minimum no longer covers every version-gated import. Telling a person on
/// such a PC the reason before the load needs the installer's own check, and
/// that WiX condition cannot be built or verified here (documented deferral
/// in the report).
pub const MIN_WINDOWS_BUILD: u32 = 15_063;
/// Minimum free disk space in bytes: 2 GB on every volume Heffy uses.
pub const MIN_FREE_DISK_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// The WebView2 user-data folder under the local data folder. `ui/win.rs`
/// hands this exact child folder to WebView2, and the shell cannot start
/// without writing in it, so the local-folder preflight probe checks it too.
pub const WEBVIEW2_PROFILE_DIR: &str = "WebView2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Code {
    UnsupportedWindows,
    UnsupportedArch,
    SMode,
    LowDisk,
    WebView2Missing,
    HeffyRunningBlocksUpgrade,
    OldVersionBlocksUpgrade,
    NoPermission,
    UacDeclined,
}

/// Every code in precedence order.
pub const ALL: [Code; 9] = [
    Code::UnsupportedWindows,
    Code::UnsupportedArch,
    Code::SMode,
    Code::LowDisk,
    Code::WebView2Missing,
    Code::NoPermission,
    Code::UacDeclined,
    Code::HeffyRunningBlocksUpgrade,
    Code::OldVersionBlocksUpgrade,
];

impl Code {
    /// The stable machine-readable name, identical in Python.
    #[rustfmt::skip]
    pub const fn name(self) -> &'static str {
        match self {
            Code::UnsupportedWindows => "unsupported_windows",
            Code::UnsupportedArch => "unsupported_arch",
            Code::SMode => "s_mode",
            Code::LowDisk => "low_disk",
            Code::WebView2Missing => "webview2_missing",
            Code::HeffyRunningBlocksUpgrade => "heffy_running_blocks_upgrade",
            Code::OldVersionBlocksUpgrade => "old_version_blocks_upgrade",
            Code::NoPermission => "no_permission",
            Code::UacDeclined => "uac_declined",
        }
    }

    /// The code with this stable name (the same names Python mirrors), or
    /// `None` for anything else.
    pub fn from_name(name: &str) -> Option<Code> {
        ALL.iter().copied().find(|code| code.name() == name)
    }
}

/// One plain sentence saying what is wrong, and one action to fix it.
#[rustfmt::skip]
pub fn message(code: Code) -> (&'static str, &'static str) {
    match code {
        Code::UnsupportedWindows => ("Heffy needs Windows 10 or Windows 11, and this PC runs a different version of Windows.", "Install Heffy on a PC with Windows 10 or Windows 11, then start it again."),
        Code::UnsupportedArch => ("Heffy needs a 64-bit x64 version of Windows, and this PC has a different processor type.", "Install Heffy on a PC with a 64-bit x64 processor, then start it again."),
        Code::SMode => ("This PC is in S mode, which only allows apps from the Microsoft Store, so Heffy cannot run here.", "Open Settings > System > Activation, switch out of S mode, then install Heffy again."),
        Code::LowDisk => ("This PC does not have enough free disk space to set up Heffy.", "Free at least 2 GB of space on the drive where Heffy is installed and saves your data, then start Heffy again."),
        Code::WebView2Missing => ("Heffy needs the Microsoft Edge WebView2 Runtime to show its windows, and it is not installed on this PC.", "Install the Microsoft Edge WebView2 Runtime from Microsoft's website, then start Heffy again."),
        Code::HeffyRunningBlocksUpgrade => ("Heffy is still running, and it must be closed before it can be updated.", "Quit Heffy from its tray icon, then run the installer again."),
        Code::OldVersionBlocksUpgrade => ("A newer version of Heffy is already installed, so this older version cannot replace it.", "Start the newer installed version of Heffy from the Start menu, or uninstall it before installing this one."),
        Code::NoPermission => ("Heffy does not have permission to write to its data folder, so it cannot save your settings.", "Start Heffy from the Start menu as your usual Windows user, or ask an administrator to repair the folder's permissions."),
        Code::UacDeclined => ("Heffy needs your permission to finish installing, and that permission was not given.", "Run the Heffy installer again and choose Yes when Windows asks for permission."),
    }
}

/// The exact two-line text shown to a person: one sentence and one action.
pub fn plain(code: Code) -> String {
    let (sentence, action) = message(code);
    format!("{sentence}\n\n{action}")
}

/// The same sentence and action as `message`, in `lang` (`en` or `ru`).
pub fn message_in(code: Code, lang: &str) -> (&'static str, &'static str) {
    if lang != "ru" {
        return message(code);
    }
    let index = match code {
        Code::UnsupportedWindows => 0,
        Code::UnsupportedArch => 1,
        Code::SMode => 2,
        Code::LowDisk => 3,
        Code::WebView2Missing => 4,
        Code::HeffyRunningBlocksUpgrade => 5,
        Code::OldVersionBlocksUpgrade => 6,
        Code::NoPermission => 7,
        Code::UacDeclined => 8,
    };
    RU[index]
}

#[rustfmt::skip]
const RU: [(&str, &str); 9] = [
    ("Для Heffy нужна Windows 10 или Windows 11, а на этом компьютере другая версия Windows.", "Установите Heffy на компьютер с Windows 10 или Windows 11 и запустите его снова."),
    ("Heffy работает только в 64-разрядной Windows для процессоров x64, а у этого компьютера процессор другого типа.", "Установите Heffy на компьютер с 64-разрядным процессором x64 и запустите его снова."),
    ("Этот компьютер работает в режиме S, в котором можно запускать только приложения из Microsoft Store, поэтому Heffy здесь не запустится.", "Откройте «Параметры» > «Система» > «Активация», выйдите из режима S и установите Heffy заново."),
    ("На этом компьютере не хватает свободного места на диске, чтобы настроить Heffy.", "Освободите не меньше 2 ГБ на диске, где установлен Heffy и хранятся его данные, и запустите Heffy снова."),
    ("Чтобы показывать свои окна, Heffy нужен Microsoft Edge WebView2 Runtime, а на этом компьютере его нет.", "Скачайте Microsoft Edge WebView2 Runtime с сайта Microsoft, установите его и запустите Heffy снова."),
    ("Heffy ещё работает, а для обновления его нужно закрыть.", "Выйдите из Heffy через значок в области уведомлений и запустите установщик снова."),
    ("Новая версия Heffy уже установлена, поэтому эту, более старую, поставить поверх нельзя.", "Запустите новую версию Heffy из меню «Пуск» или удалите её перед установкой этой."),
    ("У Heffy нет прав записи в папку с его данными, поэтому он не может сохранять ваши настройки.", "Запустите Heffy из меню «Пуск» под обычной учётной записью Windows или попросите администратора исправить права на эту папку."),
    ("Чтобы закончить установку, Heffy нужно ваше разрешение, но вы его не дали.", "Запустите установщик Heffy снова и нажмите «Да», когда Windows спросит разрешения."),
];

/// The two-line text for the start-up message box, in `lang`.
pub fn plain_in(code: Code, lang: &str) -> String {
    let (sentence, action) = message_in(code, lang);
    format!("{sentence}\n\n{action}")
}

/// A diagnostic line for logs and `doctor`: fixed code and fixed words only,
/// never a path, a file's contents or a secret.
pub fn diagnostic(code: Code) -> String {
    let (sentence, action) = message(code);
    format!("{}\n{}\n{}", code.name(), sentence, action)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    X64,
    Arm64,
    X86,
    Other,
}

/// What the checks saw. Tests build a happy value and change one field per
/// reason code; live code fills it from this PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub windows_major: u32,
    pub windows_build: u32,
    pub arch: Arch,
    pub s_mode: bool,
    pub free_disk_bytes: u64,
    /// False when every destination volume probe failed: unknown space is
    /// not the same thing as too little space.
    pub disk_space_known: bool,
    pub webview2_installed: bool,
    pub heffy_running: bool,
    pub old_version_blocks_upgrade: bool,
    pub can_write_data_dir: bool,
    /// The local data folder holds the WebView2 profile (`%LOCALAPPDATA%\Heffy\WebView2`);
    /// the shell cannot start without writing there either.
    pub can_write_local_dir: bool,
    pub uac_declined: bool,
    /// True only for first-run setup. A later launch of an installed app
    /// must not be stopped because free space dropped below the setup minimum.
    pub first_run: bool,
}

impl Facts {
    /// A PC on which Heffy runs: Windows 10/11 x64, enough disk, WebView2
    /// present, data folder writable, no upgrade in progress.
    pub fn supported() -> Facts {
        Facts {
            windows_major: 10,
            windows_build: 22_631,
            arch: Arch::X64,
            s_mode: false,
            free_disk_bytes: 8 * 1024 * 1024 * 1024,
            disk_space_known: true,
            webview2_installed: true,
            heffy_running: false,
            old_version_blocks_upgrade: false,
            can_write_data_dir: true,
            can_write_local_dir: true,
            uac_declined: false,
            first_run: true,
        }
    }
}

/// The first reason Heffy cannot run, or `None` when this PC is ready.
/// The order is the order of [`ALL`].
pub fn blocker(facts: &Facts) -> Option<Code> {
    if facts.windows_major < 10 || (facts.windows_major == 10 && facts.windows_build < MIN_WINDOWS_BUILD) {
        return Some(Code::UnsupportedWindows);
    }
    if facts.arch != Arch::X64 {
        return Some(Code::UnsupportedArch);
    }
    if facts.s_mode {
        return Some(Code::SMode);
    }
    if facts.first_run && facts.disk_space_known && facts.free_disk_bytes < MIN_FREE_DISK_BYTES {
        return Some(Code::LowDisk);
    }
    if !facts.webview2_installed {
        return Some(Code::WebView2Missing);
    }
    if !facts.can_write_data_dir || !facts.can_write_local_dir {
        return Some(Code::NoPermission);
    }
    if facts.uac_declined {
        return Some(Code::UacDeclined);
    }
    if facts.heffy_running {
        return Some(Code::HeffyRunningBlocksUpgrade);
    }
    if facts.old_version_blocks_upgrade {
        return Some(Code::OldVersionBlocksUpgrade);
    }
    None
}

/// Windows' error code when the person declines a UAC elevation prompt
/// (`ShellExecuteExW` with `runas`).
pub const ERROR_CANCELLED: u32 = 1223;

/// Maps the result of launching the installer elevated. `Err(error)` is the
/// Win32 error of the elevated launch itself (`ShellExecuteExW`): only
/// `ERROR_CANCELLED` (1223) means the person declined the permission
/// prompt. `Ok(msi_exit)` is `msiexec`'s own exit code, which is never an
/// elevation answer: 1602 stays the person's cancellation in
/// `declined.json`, and 1925 is an installer error, not proof that UAC was
/// declined. Reading the actual launch result is production code in
/// `update::finish_in`; a staged downgrade refused by the signed verifier is
/// classified on the rejection path as `old_version_blocks_upgrade`, and
/// both refusals are persisted for the app UI. `heffy_running_blocks_upgrade`
/// stays an explicit deferral until the MSI itself can be tested.
pub fn upgrade_outcome(launch: Result<i32, u32>) -> Option<Code> {
    match launch {
        Err(ERROR_CANCELLED) => Some(Code::UacDeclined),
        _ => None,
    }
}

/// The map from `PROCESSOR_ARCHITECTURE` (or `PROCESSOR_ARCHITEW6432`) to an
/// architecture; anything but x64 is refused by the app's message.
fn arch_from_env(processor: Option<&str>, w6432: Option<&str>) -> Arch {
    let name = w6432.or(processor).unwrap_or("").trim().to_ascii_uppercase();
    match name.as_str() {
        "AMD64" | "X86_64" => Arch::X64,
        "ARM64" | "AARCH64" => Arch::Arm64,
        "X86" | "I386" | "I686" => Arch::X86,
        _ => Arch::Other,
    }
}

/// True when this launch is a helper mode (headless/self-test, the update
/// hand-off, the home-repair helper) that must never see the gate. Decided
/// from the arguments alone, before any live probe runs.
pub fn gate_skips(args: &[String]) -> bool {
    args.iter().any(|a| {
        matches!(a.as_str(), "--headless-test" | "--self-test")
            || a == crate::update::FINISH_FLAG
            || a == "--repair-home-access"
    })
}

/// Which code, if any, this launch should show. `None` means continue with no
/// window and no question. Headless/self-test runs, the update hand-off and
/// the home-repair helper skip the gate. This is pure so the startup dispatch
/// is tested offline.
pub fn startup_action(args: &[String], facts: Option<&Facts>) -> Option<Code> {
    if gate_skips(args) {
        return None;
    }
    facts.and_then(blocker)
}

/// Runs at the start of the first desktop-app instance, after the
/// single-instance guard has forwarded a second launch to the running app.
/// On a ready PC it does nothing at all: no window, no question, no extra
/// click. Otherwise it shows one plain sentence and one action, then ends
/// the process.
pub fn startup_gate(args: &[String]) {
    // The skip decision comes first: a helper launch probes nothing.
    startup_gate_with(args, inspect_app);
}

/// The gate with the live inspection injectable, so tests see which probes a
/// launch really runs. Helper modes return before `inspect` is called at all.
pub fn startup_gate_with(args: &[String], inspect: impl FnOnce() -> Option<Facts>) {
    if gate_skips(args) {
        return;
    }
    if let Some(code) = inspect().as_ref().and_then(blocker) {
        crate::ui::fatal(&plain_in(
            code,
            crate::ui::lang::resolve("auto", crate::ui::lang::os_langid()),
        ));
        std::process::exit(1);
    }
}

/// The folders whose free space is checked: the roaming data folder, the
/// local data folder and the folder the program runs from. Redirected
/// folders and a non-system install drive are probed where they really are.
pub fn disk_destinations(data_dir: &Path, local_dir: &Path, exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![data_dir.to_path_buf(), local_dir.to_path_buf()];
    if let Some(dir) = exe_dir {
        dirs.push(dir.to_path_buf());
    }
    dirs
}

/// Minimum free bytes over the destinations that answered, and whether any
/// probe succeeded. A failed probe is not reported as zero free space.
pub fn probe_disk(destinations: &[PathBuf], probe: impl Fn(&Path) -> Option<u64>) -> (u64, bool) {
    let mut min: Option<u64> = None;
    for dir in destinations {
        if let Some(free) = probe(dir) {
            min = Some(min.map_or(free, |m| m.min(free)));
        }
    }
    match min {
        Some(free) => (free, true),
        None => (0, false),
    }
}

/// The nearest folder that exists at or above `path`, so a data folder not
/// made yet is probed on the volume where it will be created.
pub fn nearest_existing(path: &Path) -> Option<PathBuf> {
    path.ancestors().find(|p| p.exists()).map(Path::to_path_buf)
}

/// The live facts for one launch. `first_run` is decided before anything is
/// probed: the setup disk requirement exists only then, so a routine launch
/// of an installed app probes no volume at all before the app starts
/// listening for a second launch. `disk_probe` is injectable so tests see
/// which probes run.
#[cfg(windows)]
pub fn gather_facts(
    data_dir: &Path,
    local_dir: &Path,
    exe_dir: Option<&Path>,
    disk_probe: &dyn Fn(&Path) -> Option<u64>,
) -> Option<Facts> {
    let first_run = !data_dir.join(crate::settings::FILE).exists();
    let (windows_major, windows_build) = windows_version();
    let (free_disk_bytes, disk_space_known) = if first_run {
        let destinations = disk_destinations(data_dir, local_dir, exe_dir);
        probe_disk(&destinations, disk_probe)
    } else {
        (0, false)
    };
    Some(Facts {
        windows_major,
        windows_build,
        arch: arch_from_env(
            std::env::var("PROCESSOR_ARCHITECTURE").ok().as_deref(),
            std::env::var("PROCESSOR_ARCHITEW6432").ok().as_deref(),
        ),
        s_mode: s_mode_enabled(),
        free_disk_bytes,
        disk_space_known,
        webview2_installed: webview2_installed(),
        // A second launch opens the running app's panel instead of failing;
        // these two are installer/upgrade conditions mapped in upgrade_outcome.
        heffy_running: false,
        old_version_blocks_upgrade: false,
        can_write_data_dir: data_dir_writable_in(data_dir),
        can_write_local_dir: local_dir_writable_in(local_dir),
        uac_declined: false,
        first_run,
    })
}

#[cfg(windows)]
fn inspect_app() -> Option<Facts> {
    let data_dir = crate::settings::data_dir();
    let local_dir = crate::settings::local_dir();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    gather_facts(&data_dir, &local_dir, exe_dir.as_deref(), &free_bytes_at)
}

#[cfg(not(windows))]
fn inspect_app() -> Option<Facts> {
    None
}

#[cfg(windows)]
fn windows_version() -> (u32, u32) {
    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform_id: u32,
        csd: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }
    let mut info: OsVersionInfoW = unsafe { std::mem::zeroed() };
    info.size = std::mem::size_of::<OsVersionInfoW>() as u32;
    // SAFETY: the buffer is sized by its first field, as RtlGetVersion requires.
    let status = unsafe { RtlGetVersion(&mut info) };
    if status == 0 { (info.major, info.build) } else { (10, 0) }
}

#[cfg(windows)]
fn s_mode_enabled() -> bool {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::HSTRING;

    let key = HSTRING::from(r"SYSTEM\CurrentControlSet\Control\CI\Policy");
    let name = HSTRING::from("SkuPolicyRequired");
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &key,
            &name,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    r.is_ok() && value == 1
}

/// Free bytes on the volume that actually holds `path` (its nearest existing
/// folder), or `None` when Windows cannot answer. Never `Some(0)` on failure.
#[cfg(windows)]
fn free_bytes_at(path: &Path) -> Option<u64> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            available: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    let existing = nearest_existing(path)?;
    let wide: Vec<u16> = existing.to_string_lossy().encode_utf16().chain(Some(0)).collect();
    let mut available: u64 = 0;
    // SAFETY: a NUL-terminated path and a live output integer.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok != 0 { Some(available) } else { None }
}

/// The WebView2 channels Microsoft's loader reports besides the stable
/// Evergreen runtime. The loader returns the version with the channel name
/// appended for a preview-channel runtime (for example `120.0.2210.91-beta`),
/// and a PC whose only runtime is a preview channel is one the existing
/// shell runs on, so the gate must accept it too.
pub const WEBVIEW2_CHANNELS: [&str; 3] = ["beta", "dev", "canary"];

/// A real WebView2 runtime version: three or four dot-separated ASCII
/// numbers, a positive first number and not all zeros, optionally followed
/// by `-{beta,dev,canary}`. Rejects stale placeholders, junk and truncated
/// strings. Same policy in the doctor (`preflight_codes.py`).
pub fn valid_webview2_version(text: &str) -> bool {
    let v = text.trim();
    if v.is_empty() || v.len() > 64 {
        return false;
    }
    let (numbers, channel) = match v.split_once('-') {
        Some((n, c)) => (n, c),
        None => (v, ""),
    };
    if channel.is_empty() && numbers != v {
        // A dash with nothing after it is junk, not a channel.
        return false;
    }
    if !channel.is_empty()
        && (!WEBVIEW2_CHANNELS.contains(&channel.to_ascii_lowercase().as_str()) || channel.contains('-'))
    {
        return false;
    }
    let parts: Vec<&str> = numbers.split('.').collect();
    if !(3..=4).contains(&parts.len()) {
        return false;
    }
    let mut first = 0u32;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || part.len() > 5 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let Ok(n) = part.parse::<u32>() else {
            return false;
        };
        if i == 0 {
            first = n;
        }
    }
    first > 0
}

/// WebView2 is available when Microsoft's loader finds a real runtime for
/// this user. It checks the registry entries itself and fails on malformed
/// or stale values, so a leftover version string does not pass.
#[cfg(windows)]
fn webview2_installed() -> bool {
    use webview2_com::Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::core::{PCWSTR, PWSTR};

    let mut version = PWSTR::null();
    let hr = unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version) };
    if hr.is_err() || version.is_null() {
        return false;
    }
    let mut len = 0usize;
    // SAFETY: the loader returned a NUL-terminated string owned by COM.
    unsafe {
        while len < 128 && *version.0.add(len) != 0 {
            len += 1;
        }
    }
    let text = unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(version.0, len)) };
    // SAFETY: the pointer came from the loader and is freed once with COM's allocator.
    unsafe {
        CoTaskMemFree(Some(version.0 as *const core::ffi::c_void));
    }
    valid_webview2_version(&text)
}

/// Whether the app's own data folder can be written to. The probe file has a
/// unique name, so a leftover file from a reused PID never blocks start-up;
/// it is removed and the removal is verified. It holds no data.
fn data_dir_writable_in(dir: &Path) -> bool {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for _ in 0..16 {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let probe = dir.join(format!(".heffy-preflight-{}-{stamp}-{n}", std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
            Ok(file) => {
                drop(file);
                return std::fs::remove_file(&probe).is_ok() && !probe.exists();
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return false,
        }
    }
    false
}

/// The local data folder and the WebView2 child folder inside it: the shell
/// cannot start without writing in both, so a denied child fails here with
/// the same outcome as a denied parent.
fn local_dir_writable_in(dir: &Path) -> bool {
    data_dir_writable_in(dir) && data_dir_writable_in(&dir.join(WEBVIEW2_PROFILE_DIR))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const JARGON: [&str; 8] = [
        "hresult",
        "0x",
        "msi",
        "stack trace",
        "exception",
        "traceback",
        "win32 error",
        "error code",
    ];

    #[test]
    fn every_code_has_one_plain_sentence_and_one_action() {
        let mut seen = HashSet::new();
        for code in ALL {
            assert!(seen.insert(code.name()), "two codes share the name {}", code.name());
            let (sentence, action) = message(code);
            for text in [sentence, action] {
                assert!(text.len() > 20, "{text}");
                assert!(text.chars().next().is_some_and(|c| c.is_uppercase()), "{text}");
                assert!(text.ends_with('.'), "{text}");
                let low = text.to_ascii_lowercase();
                for word in JARGON {
                    assert!(!low.contains(word), "{word} in {text}");
                }
                assert!(!text.contains('{') && !text.contains('}'), "{text}");
            }
            assert_ne!(sentence, action);
        }
        assert_eq!(seen.len(), ALL.len());
    }

    #[allow(clippy::type_complexity)]
    #[test]
    fn every_code_comes_from_a_fake_environment() {
        type Case = (Code, fn(&mut Facts));
        let cases: [Case; 9] = [
            (Code::UnsupportedWindows, |f| {
                f.windows_major = 6;
                f.windows_build = 7601;
            }),
            (Code::UnsupportedArch, |f| f.arch = Arch::Arm64),
            (Code::SMode, |f| f.s_mode = true),
            (Code::LowDisk, |f| f.free_disk_bytes = MIN_FREE_DISK_BYTES - 1),
            (Code::WebView2Missing, |f| f.webview2_installed = false),
            (Code::HeffyRunningBlocksUpgrade, |f| f.heffy_running = true),
            (Code::OldVersionBlocksUpgrade, |f| f.old_version_blocks_upgrade = true),
            (Code::NoPermission, |f| f.can_write_data_dir = false),
            (Code::UacDeclined, |f| f.uac_declined = true),
        ];
        for (code, change) in cases {
            let mut facts = Facts::supported();
            change(&mut facts);
            assert_eq!(blocker(&facts), Some(code), "{code:?}");
            let (sentence, action) = message(code);
            let text = diagnostic(code);
            assert!(text.contains(code.name()) && text.contains(sentence) && text.contains(action));
        }
    }

    #[test]
    fn the_happy_path_has_no_blocker_and_nothing_to_show() {
        assert_eq!(blocker(&Facts::supported()), None);
    }

    #[test]
    fn windows_ten_and_eleven_pass_and_older_or_lower_builds_are_refused() {
        let mut f = Facts::supported();
        f.windows_major = 10;
        f.windows_build = MIN_WINDOWS_BUILD;
        assert_eq!(blocker(&f), None);
        f.windows_build = 22_000; // Windows 11
        assert_eq!(blocker(&f), None);
        f.windows_build = MIN_WINDOWS_BUILD - 1;
        assert_eq!(blocker(&f), Some(Code::UnsupportedWindows));
        f.windows_major = 6;
        f.windows_build = 7601;
        assert_eq!(blocker(&f), Some(Code::UnsupportedWindows));
    }

    #[test]
    fn only_x64_is_accepted_and_arch_names_are_read_the_way_windows_writes_them() {
        assert_eq!(arch_from_env(Some("AMD64"), None), Arch::X64);
        assert_eq!(arch_from_env(Some("x86"), Some("AMD64")), Arch::X64);
        assert_eq!(arch_from_env(Some("ARM64"), None), Arch::Arm64);
        assert_eq!(arch_from_env(Some("x86"), None), Arch::X86);
        assert_eq!(arch_from_env(None, None), Arch::Other);
        for arch in [Arch::Arm64, Arch::X86, Arch::Other] {
            let mut f = Facts::supported();
            f.arch = arch;
            assert_eq!(blocker(&f), Some(Code::UnsupportedArch));
        }
    }

    #[test]
    fn diagnostics_are_only_fixed_words_and_never_paths_or_secrets() {
        let mut f = Facts::supported();
        f.can_write_data_dir = false;
        f.heffy_running = true;
        assert_eq!(blocker(&f), Some(Code::NoPermission));
        let text = diagnostic(Code::NoPermission);
        let key_like = concat!("s", "k-");
        assert!(!text.contains("C:\\") && !text.contains("Users\\") && !text.contains(key_like));
        assert!(plain(Code::LowDisk).contains("\n\n"));
        assert_eq!(
            plain(Code::LowDisk),
            format!("{}\n\n{}", message(Code::LowDisk).0, message(Code::LowDisk).1)
        );
    }

    #[test]
    fn setup_space_is_checked_only_on_the_first_run() {
        let mut f = Facts::supported();
        f.free_disk_bytes = MIN_FREE_DISK_BYTES - 1;
        assert_eq!(blocker(&f), Some(Code::LowDisk));
        f.first_run = false;
        assert_eq!(
            blocker(&f),
            None,
            "a later launch must open the app even with little free space"
        );
        f.first_run = true;
        f.disk_space_known = false;
        assert_eq!(blocker(&f), None, "a failed disk probe is not reported as low space");
    }

    #[test]
    fn disk_probe_checks_every_destination_and_tells_failure_from_low_space() {
        let dests = disk_destinations(
            Path::new(r"D:\RedirectedRoaming\Heffy"),
            Path::new(r"E:\RedirectedLocal\Heffy"),
            Some(Path::new(r"F:\Apps\Heffy\bin")),
        );
        assert_eq!(dests.len(), 3);
        let probe = |p: &Path| -> Option<u64> {
            let s = p.to_string_lossy();
            if s.starts_with(r"D:\") {
                Some(9 * 1024 * 1024 * 1024)
            } else if s.starts_with(r"E:\") {
                Some(100)
            } else {
                Some(8 * 1024 * 1024 * 1024)
            }
        };
        assert_eq!(probe_disk(&dests, probe), (100, true));
        let one_failed = |p: &Path| {
            if p.to_string_lossy().starts_with(r"D:\") {
                None
            } else {
                Some(8 * 1024 * 1024 * 1024)
            }
        };
        assert_eq!(probe_disk(&dests, one_failed), (8 * 1024 * 1024 * 1024, true));
        let all_failed = |_: &Path| None;
        assert_eq!(probe_disk(&dests, all_failed), (0, false));
    }

    #[test]
    fn startup_dispatch_is_silent_on_ready_and_skips_helper_modes() {
        let ready = Facts::supported();
        assert_eq!(startup_action(&[], Some(&ready)), None);
        let mut blocked = Facts::supported();
        blocked.s_mode = true;
        assert_eq!(startup_action(&[], Some(&blocked)), Some(Code::SMode));
        for flag in [
            "--headless-test",
            "--self-test",
            "--finish-update",
            "--repair-home-access",
        ] {
            let args = vec![flag.to_string()];
            assert_eq!(startup_action(&args, Some(&blocked)), None, "{flag}");
        }
        let mut low_first = Facts::supported();
        low_first.free_disk_bytes = 0;
        assert_eq!(startup_action(&[], Some(&low_first)), Some(Code::LowDisk));
        low_first.first_run = false;
        assert_eq!(startup_action(&[], Some(&low_first)), None);
    }

    #[test]
    fn a_leftover_pid_probe_file_does_not_block_and_the_probe_is_cleaned_up() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("heffy-preflight-{}-{stamp}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let old = root.join(format!(".preflight-{}", std::process::id()));
        std::fs::write(&old, b"leftover").unwrap();
        assert!(data_dir_writable_in(&root));
        let names: Vec<String> = std::fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec![old.file_name().unwrap().to_string_lossy().into_owned()]);
        let blocker_file = root.join("not-a-dir");
        std::fs::write(&blocker_file, b"file").unwrap();
        assert!(
            !data_dir_writable_in(&blocker_file),
            "a regular file is not a writable data folder"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn webview2_version_accepts_preview_channels_and_keeps_rejecting_stale_ones() {
        for good in [
            "120.0.2210.91",
            "1.2.3",
            "131.0.2903.112",
            "120.0.2210.91-beta",
            "131.0.2903.112-dev",
            "131.0.2903.112-canary",
            "131.0.2903.112-BETA",
            " 120.0.2210.91-beta ",
        ] {
            assert!(valid_webview2_version(good), "{good}");
        }
        for bad in [
            "",
            "0.0.0.0",
            "0.0.1.0",
            "garbage",
            "120",
            "120.0",
            "120.x.0.0",
            "1.2.3.4.5",
            "-1.2.3.4",
            "120.0.2210.91-",
            "120.0.2210.91--beta",
            "120.0.2210.91-nightly",
            "120.0.2210.91-beta.9",
            "0.0.0.0-beta",
        ] {
            assert!(!valid_webview2_version(bad), "{bad}");
        }
    }

    /// The minimum build must cover every Windows API the shipped binary
    /// imports whose first version is later than Windows 10 1507: on an older
    /// build Windows refuses to load `heffy.exe` at all, so the gate's
    /// minimum is derived from the binary, not from a wish list.
    #[test]
    fn the_minimum_build_covers_every_version_gated_api_the_app_imports() {
        let gated: [(&str, u32); 5] = [
            ("GetDpiForWindow", 14_393),
            ("GetSystemMetricsForDpi", 14_393),
            ("AdjustWindowRectExForDpi", 14_393),
            ("GetDpiForMonitor", 14_393),
            ("SetProcessDpiAwarenessContext", 15_063),
        ];
        let ui = include_str!("ui/win.rs");
        let platform = include_str!("controller/platform.rs");
        for (api, build) in gated {
            assert!(
                ui.contains(api) || platform.contains(api),
                "{api} is no longer imported by the shipped sources; update the table"
            );
            assert!(
                MIN_WINDOWS_BUILD >= build,
                "MIN_WINDOWS_BUILD {MIN_WINDOWS_BUILD} does not cover {api} (needs build {build})"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_routine_launch_probes_no_volume_and_the_first_run_probes_every_destination() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("heffy-preflight-facts-{}-{stamp}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("roaming");
        let local = root.join("local");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&local).unwrap();
        let calls = std::cell::Cell::new(0usize);
        let probe = |_: &Path| {
            calls.set(calls.get() + 1);
            Some(8 * 1024 * 1024 * 1024)
        };
        let facts = gather_facts(&data, &local, Some(&root), &probe).unwrap();
        assert!(
            facts.first_run && facts.disk_space_known && calls.get() == 3,
            "calls={}",
            calls.get()
        );
        // A routine launch of an installed app probes no volume at all.
        std::fs::write(data.join(crate::settings::FILE), b"{}").unwrap();
        calls.set(0);
        let probe = |_: &Path| {
            calls.set(calls.get() + 1);
            Some(8 * 1024 * 1024 * 1024)
        };
        let facts = gather_facts(&data, &local, Some(&root), &probe).unwrap();
        assert!(!facts.first_run && !facts.disk_space_known && calls.get() == 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_skip_decision_comes_before_any_live_probe() {
        let mut calls = 0usize;
        startup_gate_with(&["--headless-test".to_string()], || {
            calls += 1;
            Some(Facts::supported())
        });
        assert_eq!(calls, 0, "a helper launch probes nothing");
        startup_gate_with(&[], || {
            calls += 1;
            Some(Facts::supported())
        });
        assert_eq!(calls, 1, "a ready launch is inspected once and shows nothing");
    }

    #[test]
    fn a_denied_data_folder_on_either_volume_is_the_same_no_permission_reason() {
        let mut data = Facts::supported();
        data.can_write_data_dir = false;
        assert_eq!(blocker(&data), Some(Code::NoPermission));
        let mut local = Facts::supported();
        local.can_write_local_dir = false;
        assert_eq!(blocker(&local), Some(Code::NoPermission));
        let mut both = Facts::supported();
        both.can_write_data_dir = false;
        both.can_write_local_dir = false;
        assert_eq!(blocker(&both), Some(Code::NoPermission));
    }

    #[test]
    fn upgrade_outcomes_use_the_shared_codes() {
        assert_eq!(upgrade_outcome(Err(ERROR_CANCELLED)), Some(Code::UacDeclined));
        assert_eq!(
            upgrade_outcome(Err(5)),
            None,
            "another launch error is not a declined prompt"
        );
        assert_eq!(upgrade_outcome(Err(0)), None);
        assert_eq!(upgrade_outcome(Ok(1602)), None, "1602 stays the person's cancellation");
        assert_eq!(
            upgrade_outcome(Ok(1925)),
            None,
            "1925 is an MSI error, never UAC declined"
        );
        assert_eq!(upgrade_outcome(Ok(0)), None);
        assert_eq!(upgrade_outcome(Ok(1603)), None);
    }

    #[test]
    fn every_code_name_round_trips_through_from_name() {
        for code in ALL {
            assert_eq!(Code::from_name(code.name()), Some(code));
        }
        assert_eq!(Code::from_name(""), None);
        assert_eq!(Code::from_name("hr"), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_denied_webview2_child_folder_fails_the_local_data_probe() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("heffy-preflight-webview-{}-{stamp}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("roaming");
        let local = root.join("local");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&local).unwrap();
        let probe = |_: &Path| Some(8 * 1024 * 1024 * 1024);
        // A fresh local folder gets its WebView2 child folder created and
        // written in; the probe file is removed again.
        let ok = gather_facts(&data, &local, Some(&root), &probe).unwrap();
        assert!(ok.can_write_local_dir, "a writable local folder and child pass");
        let child = local.join("WebView2");
        assert!(child.is_dir(), "the WebView2 child folder is created for the probe");
        assert_eq!(
            std::fs::read_dir(&child).unwrap().count(),
            0,
            "the probe file is removed"
        );
        // A file in the child's place cannot be the WebView2 folder.
        let blocked = root.join("blocked");
        std::fs::create_dir_all(&blocked).unwrap();
        std::fs::write(blocked.join("WebView2"), b"not a folder").unwrap();
        let facts = gather_facts(&data, &blocked, Some(&root), &probe).unwrap();
        assert!(facts.can_write_data_dir);
        assert!(
            !facts.can_write_local_dir,
            "a denied WebView2 child folder fails the local data probe"
        );
        let mut supported = Facts::supported();
        supported.can_write_local_dir = facts.can_write_local_dir;
        assert_eq!(blocker(&supported), Some(Code::NoPermission));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn every_code_has_a_russian_sentence_and_action() {
        let expected: [(Code, &str, &str); 9] = [
            (
                Code::UnsupportedWindows,
                "Для Heffy нужна Windows 10 или Windows 11, а на этом компьютере другая версия Windows.",
                "Установите Heffy на компьютер с Windows 10 или Windows 11 и запустите его снова.",
            ),
            (
                Code::UnsupportedArch,
                "Heffy работает только в 64-разрядной Windows для процессоров x64, а у этого компьютера процессор другого типа.",
                "Установите Heffy на компьютер с 64-разрядным процессором x64 и запустите его снова.",
            ),
            (
                Code::SMode,
                "Этот компьютер работает в режиме S, в котором можно запускать только приложения из Microsoft Store, поэтому Heffy здесь не запустится.",
                "Откройте «Параметры» > «Система» > «Активация», выйдите из режима S и установите Heffy заново.",
            ),
            (
                Code::LowDisk,
                "На этом компьютере не хватает свободного места на диске, чтобы настроить Heffy.",
                "Освободите не меньше 2 ГБ на диске, где установлен Heffy и хранятся его данные, и запустите Heffy снова.",
            ),
            (
                Code::WebView2Missing,
                "Чтобы показывать свои окна, Heffy нужен Microsoft Edge WebView2 Runtime, а на этом компьютере его нет.",
                "Скачайте Microsoft Edge WebView2 Runtime с сайта Microsoft, установите его и запустите Heffy снова.",
            ),
            (
                Code::HeffyRunningBlocksUpgrade,
                "Heffy ещё работает, а для обновления его нужно закрыть.",
                "Выйдите из Heffy через значок в области уведомлений и запустите установщик снова.",
            ),
            (
                Code::OldVersionBlocksUpgrade,
                "Новая версия Heffy уже установлена, поэтому эту, более старую, поставить поверх нельзя.",
                "Запустите новую версию Heffy из меню «Пуск» или удалите её перед установкой этой.",
            ),
            (
                Code::NoPermission,
                "У Heffy нет прав записи в папку с его данными, поэтому он не может сохранять ваши настройки.",
                "Запустите Heffy из меню «Пуск» под обычной учётной записью Windows или попросите администратора исправить права на эту папку.",
            ),
            (
                Code::UacDeclined,
                "Чтобы закончить установку, Heffy нужно ваше разрешение, но вы его не дали.",
                "Запустите установщик Heffy снова и нажмите «Да», когда Windows спросит разрешения.",
            ),
        ];
        let mut seen = HashSet::new();
        for (code, sentence, action) in expected {
            assert!(seen.insert(code.name()), "two cases for {}", code.name());
            let (ru_sentence, ru_action) = message_in(code, "ru");
            assert!(!ru_sentence.is_empty() && !ru_action.is_empty());
            assert!(ru_sentence.ends_with('.') && ru_action.ends_with('.'));
            assert!(!ru_sentence.contains('\u{2014}') && !ru_sentence.contains('\u{2013}'));
            assert!(!ru_action.contains('\u{2014}') && !ru_action.contains('\u{2013}'));
            assert!(
                ru_sentence.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)),
                "{ru_sentence}"
            );
            assert!(
                ru_action.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)),
                "{ru_action}"
            );
            assert_eq!((ru_sentence, ru_action), (sentence, action), "{code:?}");
            assert_eq!(message_in(code, "en"), message(code), "{code:?}");
            assert_eq!(message_in(code, "de"), message(code), "{code:?}");
        }
        assert_eq!(seen.len(), ALL.len(), "every code has a pinned Russian pair");
    }

    #[test]
    fn plain_in_keeps_the_two_line_shape() {
        for code in ALL {
            assert_eq!(plain_in(code, "en"), plain(code));
            let (sentence, action) = message_in(code, "ru");
            let text = plain_in(code, "ru");
            assert_eq!(text, format!("{sentence}\n\n{action}"));
            assert!(text.contains("\n\n"));
            assert_eq!(text.matches("\n\n").count(), 1);
            assert!(!text.ends_with('\n'));
        }
    }
}
