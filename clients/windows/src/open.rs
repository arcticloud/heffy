//! `open "..."` on Windows, the decisions: which app or folder a name
//! means, whether it is the session's target, which windows are its own.
//! Pure, so the rules are tested on any OS; `win::open` reads the Start menu
//! (shell:AppsFolder, the Start Menu Programs folders), the App Paths
//! registry and the window list, and launches.
//!
//! Resolution, in order (as the macOS client: a path, a home folder, then an
//! app):
//! 1. A path: `C:\...` or `~\...`, only an existing plain folder. Never a
//!    UNC or device path, an alternate data stream or a shell namespace
//!    junction (`name.{CLSID}`), and a path never falls through to an app.
//! 2. A home folder by name: Desktop, Documents, Downloads, Pictures, Music,
//!    Videos (Movies), home.
//! 3. A well-known app by its English name, whatever the Windows language:
//!    Notepad, Calculator, Settings, File Explorer, Paint, Task Manager...
//! 4. The Start menu's apps by display name: exact, then ignoring
//!    punctuation, then the executable's name, then whole words ("Chrome" is
//!    Google Chrome) when only one app fits. Uninstallers, read-mes, help and
//!    web links never match loosely.
//! 5. App Paths (`chrome` is chrome.exe).

/// What ShellExecuteEx (or the Store app activation) starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// An executable (path or a name on the search path), a shortcut or a
    /// system URI (`ms-settings:`).
    Shell(String),
    /// A Start menu app by its shell:AppsFolder parsing name: a Store app
    /// id (`Microsoft.WindowsCalculator_8wekyb3d8bbwe!App`) or a desktop
    /// app's id (`Chrome`).
    AppsFolder(String),
}

/// One app the name may mean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    /// The name the Start menu shows ("Google Chrome").
    pub name: String,
    pub launch: Launch,
    /// The program file when known (a full path, or a file name such as
    /// `notepad.exe`): finds it running and tells whether it is the target.
    pub exe: Option<String>,
    /// A Store app's id (`Family_publisher!App`): its windows' processes run
    /// from that package's folder.
    pub package: Option<String>,
    /// Always opens a new window (File Explorer), never switches to one.
    pub fresh: bool,
}

impl AppEntry {
    fn new(name: &str, launch: Launch, exe: Option<&str>) -> Self {
        AppEntry {
            name: name.to_string(),
            launch,
            exe: exe.map(str::to_string),
            package: None,
            fresh: false,
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn opens_settings_page(&self) -> bool {
        matches!(&self.launch, Launch::Shell(uri) if SETTINGS_PAGES.iter().any(|(_, page)| *page == uri))
    }
}

/// A home folder by its spoken name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeFolder {
    Profile,
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
}

/// What a name resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    App(AppEntry),
    Folder(String),
}

/// Lowercase, trimmed, whitespace collapsed, ™ and ® dropped, a trailing
/// `.exe` or `.lnk` dropped: "Notepad.EXE " and "notepad" are the same.
pub fn normalize(name: &str) -> String {
    let words: Vec<String> = name
        .split_whitespace()
        .map(|w| w.chars().filter(|c| !matches!(c, '™' | '®' | '©')).collect::<String>())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    let joined = words.join(" ");
    for ext in [".exe", ".lnk"] {
        if let Some(stem) = joined.strip_suffix(ext)
            && !stem.is_empty()
        {
            return stem.to_string();
        }
    }
    joined
}

/// Letters and digits only: "Notepad++" and "notepad ++" agree, as do
/// "Visual Studio Code" and "visualstudiocode".
fn compact(name: &str) -> String {
    normalize(name)
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '+')
        .collect()
}

/// The program file's name without folder or `.exe`, lowercase.
pub fn exe_stem(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let lower = file.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// A home folder name ("downloads", "my documents", "home").
pub fn home_folder(name: &str) -> Option<HomeFolder> {
    Some(match normalize(name).as_str() {
        "home" | "home folder" | "user folder" | "my folder" => HomeFolder::Profile,
        "desktop" => HomeFolder::Desktop,
        "documents" | "my documents" => HomeFolder::Documents,
        "downloads" | "my downloads" => HomeFolder::Downloads,
        "pictures" | "my pictures" | "photos folder" => HomeFolder::Pictures,
        "music" | "my music" => HomeFolder::Music,
        "videos" | "my videos" | "movies" => HomeFolder::Videos,
        _ => return None,
    })
}

/// Windows' own folders, from GetSystemDirectoryW and
/// GetSystemWindowsDirectoryW: `C:\Windows\System32` and `C:\Windows`.
/// Empty when they could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SystemDirs {
    pub system32: String,
    pub windows: String,
}

const CALCULATOR_ID: &str = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";
const PAINT_ID: &str = "Microsoft.Paint_8wekyb3d8bbwe!App";
const SNIPPING_ID: &str = "Microsoft.ScreenSketch_8wekyb3d8bbwe!App";
const TERMINAL_ID: &str = "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App";

/// An App Paths value that may be started: a program (`.exe`) on a local
/// drive letter. A relative value would be found from the current folder
/// (S2); a network (UNC) one would reach out to another machine just to be
/// looked at (AUDIT-R1 1.4).
pub fn app_path_value(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/')
        && !path[3..]
            .chars()
            .any(|c| c.is_control() || matches!(c, ':' | '"' | '<' | '>' | '*' | '?' | '|'))
        && path[3..]
            .split(['\\', '/'])
            .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
        && path.to_ascii_lowercase().ends_with(".exe")
}

/// The launch step must start a program, not execute a shortcut's command
/// line or ask the shell to resolve an opaque desktop app ID. The caller
/// checks the returned path's real file and the application's own paths.
pub fn launch_executable(entry: &AppEntry, shortcut: &dyn Fn(&str) -> Option<(String, String)>) -> Option<String> {
    let path = match &entry.launch {
        Launch::Shell(file) if file.to_ascii_lowercase().ends_with(".lnk") => {
            let (target, args) = shortcut(file)?;
            if !args.trim().is_empty() {
                return None;
            }
            target
        }
        Launch::Shell(file) => file.clone(),
        Launch::AppsFolder(_) => entry.exe.clone()?,
    };
    (app_path_value(&path) && !launch_script_host(&path)).then_some(path)
}

/// The system command hosts are available by their explicit built-in names
/// only. A registry alias or shortcut must not select one for another app.
pub fn launch_script_host(path: &str) -> bool {
    matches!(
        exe_stem(path).as_str(),
        "cmd" | "powershell" | "pwsh" | "wscript" | "cscript" | "mshta" | "rundll32" | "regsvr32"
    )
}

/// `dir\file` when `dir` is a real drive path, else None.
fn under(dir: &str, file: &str) -> Option<String> {
    let b = dir.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
        .then(|| format!("{}\\{file}", dir.trim_end_matches('\\')))
}

const SETTINGS_HOME: &str = "ms-settings:";
const SETTINGS_PAGES: &[(&[&str], &str)] = &[
    (&["sound", "volume"], "ms-settings:sound"),
    (&["display", "screen"], "ms-settings:display"),
    (&["bluetooth"], "ms-settings:bluetooth"),
    (&["wi-fi", "wifi"], "ms-settings:network-wifi"),
    (&["network", "internet"], "ms-settings:network-status"),
    (&["vpn"], "ms-settings:network-vpn"),
    (&["notifications"], "ms-settings:notifications"),
    (&["battery", "power"], "ms-settings:powersleep"),
    (&["storage"], "ms-settings:storagesense"),
    (&["apps", "installed apps"], "ms-settings:appsfeatures"),
    (&["default apps"], "ms-settings:defaultapps"),
    (&["startup apps"], "ms-settings:startupapps"),
    (&["date and time", "time"], "ms-settings:dateandtime"),
    (&["language"], "ms-settings:regionlanguage"),
    (&["keyboard", "typing"], "ms-settings:typing"),
    (&["mouse"], "ms-settings:mousetouchpad"),
    (&["touchpad"], "ms-settings:devices-touchpad"),
    (&["printers"], "ms-settings:printers"),
    (&["camera privacy"], "ms-settings:privacy-webcam"),
    (&["microphone privacy", "microphone"], "ms-settings:privacy-microphone"),
    (&["wallpaper", "background"], "ms-settings:personalization-background"),
    (&["colors", "dark mode"], "ms-settings:colors"),
    (&["lock screen"], "ms-settings:lockscreen"),
    (&["taskbar"], "ms-settings:taskbar"),
    (&["windows update", "update"], "ms-settings:windowsupdate"),
    (&["accounts"], "ms-settings:yourinfo"),
    (&["night light"], "ms-settings:nightlight"),
    (&["about", "system information"], "ms-settings:about"),
];
pub(crate) const RECYCLE_BIN_URI: &str = "shell:RecycleBinFolder";

#[cfg(any(windows, test))]
pub(crate) fn builtin_open_uri(uri: &str) -> bool {
    matches!(uri, SETTINGS_HOME | RECYCLE_BIN_URI) || SETTINGS_PAGES.iter().any(|(_, page)| *page == uri)
}

fn settings(uri: &str) -> AppEntry {
    AppEntry {
        package: Some("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel".into()),
        ..AppEntry::new("Settings", Launch::Shell(uri.into()), Some("SystemSettings.exe"))
    }
}

fn settings_page(name: &str) -> Option<AppEntry> {
    let page = name
        .strip_prefix("settings ")
        .or_else(|| name.strip_suffix(" in settings"))
        .or_else(|| name.strip_suffix(" settings"))?;
    SETTINGS_PAGES
        .iter()
        .find(|(names, _)| names.contains(&page))
        .map(|(_, uri)| settings(uri))
}

/// Windows' own apps by their English names, whatever the system language
/// (the Start menu shows "Проводник" for File Explorer on a Russian
/// Windows). Never a bare file name (S2): ShellExecuteEx looks for one in
/// the current folder first, where a cloned repository or an unpacked
/// archive may hold a planted `notepad.exe`. Programs by their full path in
/// Windows' own folders, Store apps (Calculator, Paint, Snipping Tool,
/// Terminal) by their app id, Settings by its URI. An app whose folder is
/// unknown is not offered.
pub fn well_known(name: &str, dirs: &SystemDirs) -> Option<AppEntry> {
    let sys = |file: &str| under(&dirs.system32, file).map(Launch::Shell);
    let store = |name: &str, id: &str, exe: &str| AppEntry {
        package: Some(id.to_string()),
        ..AppEntry::new(name, Launch::AppsFolder(id.to_string()), Some(exe))
    };
    let e = match normalize(name).as_str() {
        "notepad" => AppEntry::new("Notepad", sys("notepad.exe")?, Some("notepad.exe")),
        "calculator" | "calc" => store("Calculator", CALCULATOR_ID, "CalculatorApp.exe"),
        "settings" | "windows settings" | "pc settings" => settings(SETTINGS_HOME),
        "recycle bin" | "trash" => AppEntry {
            fresh: true,
            ..AppEntry::new(
                "Recycle Bin",
                Launch::Shell(RECYCLE_BIN_URI.into()),
                Some("explorer.exe"),
            )
        },
        "file explorer" | "explorer" | "windows explorer" | "this pc" | "my computer" => AppEntry {
            fresh: true,
            ..AppEntry::new(
                "File Explorer",
                Launch::Shell(under(&dirs.windows, "explorer.exe")?),
                Some("explorer.exe"),
            )
        },
        "paint" | "mspaint" | "microsoft paint" => store("Paint", PAINT_ID, "mspaint.exe"),
        "task manager" | "taskmgr" => AppEntry::new("Task Manager", sys("Taskmgr.exe")?, Some("Taskmgr.exe")),
        "command prompt" | "cmd" => AppEntry::new("Command Prompt", sys("cmd.exe")?, Some("cmd.exe")),
        "powershell" | "windows powershell" => AppEntry::new(
            "Windows PowerShell",
            sys(r"WindowsPowerShell\v1.0\powershell.exe")?,
            Some("powershell.exe"),
        ),
        "terminal" | "windows terminal" => store("Terminal", TERMINAL_ID, "WindowsTerminal.exe"),
        "control panel" => AppEntry::new("Control Panel", sys("control.exe")?, Some("control.exe")),
        "snipping tool" => store("Snipping Tool", SNIPPING_ID, "SnippingTool.exe"),
        name => return settings_page(name),
    };
    Some(e)
}

/// The System32 program that stands in for a well-known Store app Windows
/// cannot activate (Windows 10, LTSC): Calculator, Paint, Snipping Tool.
/// None for any other id.
pub fn store_fallback(app_id: &str, dirs: &SystemDirs) -> Option<String> {
    let file = match app_id {
        CALCULATOR_ID => "calc.exe",
        PAINT_ID => "mspaint.exe",
        SNIPPING_ID => "SnippingTool.exe",
        _ => return None,
    };
    under(&dirs.system32, file)
}

/// A path the user typed: `C:\...` (or with `/`) or `~` and `~\...` under
/// the home folder. Some(None): it is a path, but one never opened (UNC,
/// device, a stream, a namespace junction, wildcard characters). None: not a
/// path at all.
pub fn path_spec(text: &str, home: &str) -> Option<Option<String>> {
    let t = text.trim();
    let b = t.as_bytes();
    let path = if t == "~" {
        home.to_string()
    } else if let Some(rest) = t.strip_prefix("~\\").or_else(|| t.strip_prefix("~/")) {
        format!("{}\\{}", home.trim_end_matches(['\\', '/']), rest)
    } else if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') {
        t.to_string()
    } else if t.starts_with("\\\\") || t.starts_with("//") || t.starts_with('\\') || t.starts_with('/') {
        return Some(None); // UNC, device or rootless: never
    } else {
        return None;
    };
    let path = path.replace('/', "\\");
    let after_drive = path.get(2..).unwrap_or("");
    let bad = after_drive.contains(':')
        || path.contains(['*', '?', '"', '<', '>', '|'])
        || path.chars().any(char::is_control)
        || path
            .split('\\')
            .any(|part| part.contains(".{") || part.starts_with("::"));
    Some((!bad).then_some(path))
}

/// Never matched loosely: an exact name is the user's choice, but "Zoom"
/// must not become "Uninstall Zoom".
pub fn is_junk(name: &str) -> bool {
    let n = normalize(name);
    const WORDS: [&str; 18] = [
        "uninstall",
        "uninstaller",
        "remove",
        "readme",
        "read me",
        "help",
        "documentation",
        "manual",
        "manuals",
        "docs",
        "license",
        "release notes",
        "website",
        "web site",
        "support",
        "what's new",
        "changelog",
        "setup",
    ];
    WORDS.iter().any(|w| contains_words(&n, w))
}

/// `phrase` appears in `name` as whole words, in order.
fn contains_words(name: &str, phrase: &str) -> bool {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric() && c != '+' && c != '\'')
        .filter(|w| !w.is_empty())
        .collect();
    let want: Vec<&str> = phrase
        .split(|c: char| !c.is_alphanumeric() && c != '+' && c != '\'')
        .filter(|w| !w.is_empty())
        .collect();
    !want.is_empty() && words.windows(want.len()).any(|w| w == want.as_slice())
}

/// The app `want` names among `entries` (the Start menu's): exact name,
/// then the name without punctuation, then the program's file name, then
/// whole words when exactly one app (or one shortest name) fits.
pub fn best_match<'a>(want: &str, entries: &'a [AppEntry]) -> Option<&'a AppEntry> {
    let w = normalize(want);
    if w.is_empty() {
        return None;
    }
    if let Some(e) = entries.iter().find(|e| normalize(&e.name) == w) {
        return Some(e);
    }
    let wc = compact(want);
    if !wc.is_empty()
        && let Some(e) = entries.iter().find(|e| compact(&e.name) == wc)
    {
        return Some(e);
    }
    if let Some(e) = entries
        .iter()
        .find(|e| !is_junk(&e.name) && e.exe.as_deref().is_some_and(|x| exe_stem(x) == w))
    {
        return Some(e);
    }
    if w.chars().count() < 3 || is_junk(&w) {
        return None;
    }
    let fits: Vec<&AppEntry> = entries
        .iter()
        .filter(|e| !is_junk(&e.name) && contains_words(&normalize(&e.name), &w))
        .collect();
    let shortest = fits.iter().map(|e| e.name.chars().count()).min()?;
    let mut best = fits.into_iter().filter(|e| e.name.chars().count() == shortest);
    let first = best.next()?;
    // Two different apps of the same length: ambiguous, ask for the name.
    best.all(|e| normalize(&e.name) == normalize(&first.name))
        .then_some(first)
}

/// A Start menu app from its shell:AppsFolder display and parsing names.
/// `known` turns a `{GUID}` known-folder prefix into its path. Only
/// programs: documents, help files and web links listed there are dropped.
pub fn apps_folder_entry(name: &str, parsing: &str, known: &dyn Fn(&str) -> Option<String>) -> Option<AppEntry> {
    let name = name.trim();
    let parsing = parsing.trim();
    if name.is_empty() || parsing.is_empty() {
        return None;
    }
    if parsing.contains('!') {
        // A Store app.
        return Some(AppEntry {
            package: Some(parsing.to_string()),
            ..AppEntry::new(name, Launch::AppsFolder(parsing.to_string()), None)
        });
    }
    if parsing.contains(['\\', '/']) {
        let path = match parsing.strip_prefix('{') {
            Some(rest) => {
                let (guid, tail) = rest.split_once('}')?;
                format!("{}{}", known(&format!("{{{guid}}}"))?.trim_end_matches('\\'), tail)
            }
            None => parsing.to_string(),
        };
        // A relative program path would be looked up from the current folder.
        if !path.to_lowercase().ends_with(".exe") || under(&path, "").is_none() {
            return None;
        }
        return Some(AppEntry::new(name, Launch::Shell(path.clone()), Some(&path)));
    }
    // A desktop app's own id (`Chrome`, `MSEdge`): App Paths may name its file.
    Some(AppEntry::new(name, Launch::AppsFolder(parsing.to_string()), None))
}

/// A simple app name as an App Paths key (`chrome` -> `chrome.exe`), or None.
pub fn app_paths_key(name: &str) -> Option<String> {
    let n = normalize(name);
    let ok = !n.is_empty()
        && n.len() <= 64
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'));
    ok.then(|| format!("{n}.exe"))
}

/// A Store app's process runs from its package folder:
/// `...\WindowsApps\Microsoft.WindowsCalculator_11.2405.2.0_x64__8wekyb3d8bbwe\...`
/// for `Microsoft.WindowsCalculator_8wekyb3d8bbwe!App`.
pub fn package_matches(package: &str, image_path: &str) -> bool {
    let family = package.split('!').next().unwrap_or(package);
    let Some((name, publisher)) = family.rsplit_once('_') else {
        return false;
    };
    let (name, publisher) = (name.to_lowercase(), publisher.to_lowercase());
    image_path.split(['\\', '/']).any(|part| {
        let part = part.to_lowercase();
        part.starts_with(&format!("{name}_")) && part.ends_with(&format!("__{publisher}"))
    })
}

/// Is `entry`, asked for as `text`, the app a session is bound to? The
/// target is known by its name (`--private NAME`, the executable's name),
/// its program file and that file's description ("Microsoft Edge").
pub fn is_target(
    text: &str,
    entry: Option<&AppEntry>,
    target_name: &str,
    image: Option<&str>,
    description: Option<&str>,
) -> bool {
    let named = |n: &str| {
        let n = normalize(n);
        !n.is_empty() && (n == normalize(target_name) || image.is_some_and(|i| exe_stem(i) == n))
    };
    if named(text) || description.is_some_and(|d| !d.trim().is_empty() && normalize(d) == normalize(text)) {
        return true;
    }
    let Some(e) = entry else {
        return false;
    };
    if description.is_some_and(|d| !d.trim().is_empty() && normalize(d) == normalize(&e.name)) {
        return true;
    }
    let Some(image) = image else {
        return false;
    };
    e.exe.as_deref().is_some_and(|x| exe_stem(x) == exe_stem(image))
        || e.package.as_deref().is_some_and(|p| package_matches(p, image))
}

/// Private mode `open` (S11b): the target named by its own name (`named`),
/// or a resolved app that `is_target` accepts, is opened (`Ok` with what it
/// resolved to); anything else, an app, a folder or a name that resolves to
/// nothing on this machine, gets the same `off_target_app`, so the model
/// cannot probe what is installed.
pub fn private_open<'a>(
    named: bool,
    resolved: Option<&'a Resolved>,
    is_target: &dyn Fn(&AppEntry) -> bool,
) -> Result<Option<&'a AppEntry>, &'static str> {
    use heffy_client_core::open::OFF_TARGET;
    if named {
        return Ok(None);
    }
    match resolved {
        Some(Resolved::App(e)) if is_target(e) => Ok(Some(e)),
        _ => Err(OFF_TARGET),
    }
}

/// Whether `bytes` bytes at `ptr` lie wholly inside `block` (start, length
/// in bytes) and `ptr` is aligned to `align` (S11e: VerQueryValueW hands back
/// a pointer and a length taken from the file's own version resource).
pub fn in_block(block: (usize, usize), ptr: usize, bytes: usize, align: usize) -> bool {
    let (start, len) = block;
    let Some(end) = ptr.checked_add(bytes) else {
        return false;
    };
    ptr != 0 && ptr >= start && end <= start.saturating_add(len) && ptr % align.max(1) == 0
}

/// A web browser by its program file: a web link opens in a target that is one.
pub fn is_browser(image_path: &str) -> bool {
    matches!(
        exe_stem(image_path).as_str(),
        "chrome" | "msedge" | "firefox" | "brave" | "opera" | "vivaldi" | "arc" | "chromium" | "librewolf" | "waterfox"
    )
}

/// `open` never starts, switches to or brings forward Heffy itself or
/// its brain: a page could tell the agent to open Heffy and change its
/// settings.
pub const OWN_APP: &str = "open_failed: Heffy does not open or bring forward itself or its brain";

/// Whether `entry` is Heffy: the Start menu's "Heffy", or its program file is
/// Heffy's (`is_own`, from [`crate::winlist::is_own_image`]).
/// Anything else that turns out to be Heffy once found is refused by its
/// window's process.
pub fn is_heffy(entry: &AppEntry, is_own: &dyn Fn(&str) -> bool) -> bool {
    matches!(normalize(&entry.name).as_str(), "heffy")
        || entry.exe.as_deref().is_some_and(is_own)
        || matches!(&entry.launch, Launch::Shell(f) if is_own(f))
}

/// Is a window of process `image` one of `entry`'s?
pub fn runs_as(entry: &AppEntry, image: &str) -> bool {
    entry.exe.as_deref().is_some_and(|x| exe_stem(x) == exe_stem(image))
        || entry.package.as_deref().is_some_and(|p| package_matches(p, image))
}

/// Windows that are the shell itself (taskbar, desktop), never an app's.
pub fn is_shell_window(class: &str) -> bool {
    matches!(
        class,
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW" | "NotifyIconOverflowWindow"
    )
}

/// `"url"` as one argument for a browser's command line (links are checked:
/// no quotes, spaces or backslashes).
pub fn quoted_arg(url: &str) -> Option<String> {
    (!url.contains(['"', ' ', '\\']) && !url.starts_with('-')).then(|| format!("\"{url}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, exe: Option<&str>) -> AppEntry {
        AppEntry::new(name, Launch::Shell(exe.unwrap_or(name).into()), exe)
    }

    /// AUDIT-R1 1.4: App Paths values are programs on a local drive only.
    #[test]
    fn app_paths_are_local_programs_only() {
        assert!(app_path_value(r"C:\Program Files\App\app.exe"));
        assert!(app_path_value(r"d:/Tools/APP.EXE"));
        for bad in [
            r"\\host\share\app.exe",
            r"//host/share/app.exe",
            r"app.exe",
            r"Tools\app.exe",
            r"C:app.exe",
            r"C:\Program Files\App\app.cmd",
            r"C:\Program Files\App\file:payload.exe",
            r"C:\Windows\..\App\app.exe",
            r"C:\Windows.\app.exe",
            r"C:\Windows \app.exe",
            r"\\?\UNC\host\share\app.exe",
            "",
        ] {
            assert!(!app_path_value(bad), "{bad}");
        }
    }

    #[test]
    fn launch_resolution_does_not_execute_a_shortcut_command_line() {
        let entry = AppEntry::new("Editor", Launch::Shell(r"C:\Menu\Editor.lnk".into()), None);
        assert_eq!(
            launch_executable(&entry, &|_| Some((r"C:\Tools\editor.exe".into(), "".into()))),
            Some(r"C:\Tools\editor.exe".into())
        );
        for target in [r"C:\Windows\System32\cmd.exe", r"C:\Tools\editor.exe"] {
            assert_eq!(
                launch_executable(&entry, &|_| Some((target.into(), "/c payload".into()))),
                None
            );
        }
        for target in [
            r"\\host\share\app.exe",
            r"C:\Tools\script.cmd",
            r"C:\Tools\note.txt",
            r"C:\Tools\x:payload.exe",
        ] {
            assert_eq!(
                launch_executable(&entry, &|_| Some((target.into(), String::new()))),
                None
            );
        }
        assert_eq!(launch_executable(&entry, &|_| None), None);
        let opaque = AppEntry::new("Editor", Launch::AppsFolder("Unresolved.ID".into()), None);
        assert_eq!(launch_executable(&opaque, &|_| None), None);
        let planted = AppEntry::new(
            "Browser",
            Launch::Shell(r"C:\Windows\System32\cmd.exe".into()),
            Some(r"C:\Windows\System32\cmd.exe"),
        );
        assert_eq!(launch_executable(&planted, &|_| None), None);
    }

    #[test]
    fn heffy_and_its_brain_are_never_opened() {
        let exe = r"C:\Program Files\Heffy\bin\heffy-app.exe";
        let own = |p: &str| crate::winlist::is_own_image(p, exe);
        for e in [
            entry("Heffy", Some(exe)),
            entry("heffy", None),
            entry("My helper", Some(r"C:\Program Files\Heffy\brain\python\python.exe")),
            entry("brain", Some("heffy-brain.exe")),
        ] {
            assert!(is_heffy(&e, &own), "{e:?}");
        }
        let heffy = r"C:\Program Files\Heffy\bin\heffy.exe";
        let own_heffy = |p: &str| crate::winlist::is_own_image(p, heffy);
        for e in [
            entry("Heffy", Some(heffy)),
            entry("heffy", None),
            entry("My helper", Some(r"C:\Program Files\Heffy\brain\python\python.exe")),
        ] {
            assert!(is_heffy(&e, &own_heffy), "{e:?}");
        }
        for e in [
            entry("Notepad", Some("notepad.exe")),
            entry("Python 3.12", Some(r"C:\Python312\python.exe")),
            entry("Free Fall game", Some("game.exe")),
            // The test fixture is not Heffy.
            entry("Heffy Fixture", Some(r"C:\ft\heffy-fixture.exe")),
        ] {
            assert!(!is_heffy(&e, &own), "{e:?}");
        }
        assert!(OWN_APP.starts_with("open_failed: "));
    }

    #[test]
    fn names_normalize() {
        assert_eq!(normalize("  Notepad.EXE "), "notepad");
        assert_eq!(normalize("Google   Chrome"), "google chrome");
        assert_eq!(normalize("Word™"), "word");
        assert_eq!(normalize(".exe"), ".exe");
        assert_eq!(
            exe_stem(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            "chrome"
        );
    }

    #[test]
    fn home_folders_and_well_known_apps_by_english_name() {
        assert_eq!(home_folder("Downloads"), Some(HomeFolder::Downloads));
        assert_eq!(home_folder("movies"), Some(HomeFolder::Videos));
        assert_eq!(home_folder("Notepad"), None);
        assert_eq!(
            well_known("notepad", &dirs()).unwrap().launch,
            Launch::Shell(r"C:\Windows\System32\notepad.exe".into())
        );
        let calc = well_known("Calculator", &dirs()).unwrap();
        assert!(calc.package.is_some() && calc.exe.as_deref() == Some("CalculatorApp.exe"));
        assert_eq!(
            well_known("Settings", &dirs()).unwrap().launch,
            Launch::Shell("ms-settings:".into())
        );
        assert!(
            well_known("File Explorer", &dirs()).unwrap().fresh,
            "explorer always opens a window"
        );
        assert_eq!(well_known("Slack", &dirs()), None);
    }

    #[test]
    fn paths_are_folders_only_and_never_unc_or_streams() {
        let home = r"C:\Users\me";
        assert_eq!(path_spec("Notepad", home), None);
        assert_eq!(path_spec("~", home), Some(Some(home.into())));
        assert_eq!(
            path_spec("~/Downloads", home),
            Some(Some(r"C:\Users\me\Downloads".into()))
        );
        assert_eq!(path_spec(r"D:\Work", home), Some(Some(r"D:\Work".into())));
        assert_eq!(path_spec("C:/Work/a", home), Some(Some(r"C:\Work\a".into())));
        for never in [
            r"\\server\share",
            "//server/share",
            r"\\?\C:\x",
            r"\Windows",
            r"C:\dir:stream",
            r"C:\x\Control.{21EC2020-3AEA-1069-A2DD-08002B30309D}",
            r"C:\x\*",
        ] {
            assert_eq!(path_spec(never, home), Some(None), "{never}");
        }
    }

    #[test]
    fn matching_is_exact_first_then_safe_and_loose() {
        let apps = vec![
            entry("Google Chrome", Some(r"C:\Chrome\chrome.exe")),
            entry("Uninstall Zoom", Some(r"C:\Zoom\uninstall.exe")),
            entry("Zoom", Some(r"C:\Zoom\Zoom.exe")),
            entry("Microsoft Word", Some(r"C:\Office\WINWORD.EXE")),
            entry("WordPad", None),
            entry("Notepad++", Some(r"C:\npp\notepad++.exe")),
            entry("Visual Studio Code", Some(r"C:\Code\Code.exe")),
            entry("Visual Studio 2022", Some(r"C:\VS\devenv.exe")),
            entry("Python 3.13 (64-bit)", Some(r"C:\py\python.exe")),
            entry("Python 3.13 Manuals (64-bit)", None),
        ];
        let name = |q: &str| best_match(q, &apps).map(|e| e.name.as_str());
        assert_eq!(name("google chrome"), Some("Google Chrome"));
        assert_eq!(name("Chrome"), Some("Google Chrome"), "whole word");
        assert_eq!(name("chrome.exe"), Some("Google Chrome"), "program file");
        assert_eq!(name("Zoom"), Some("Zoom"), "never the uninstaller");
        assert_eq!(
            name("uninstall zoom"),
            Some("Uninstall Zoom"),
            "only when asked by its exact name"
        );
        assert_eq!(name("Word"), Some("Microsoft Word"), "a whole word, not WordPad");
        assert_eq!(name("winword"), Some("Microsoft Word"));
        assert_eq!(name("notepad ++"), Some("Notepad++"));
        assert_eq!(name("Visual Studio"), None, "two apps fit: ambiguous");
        assert_eq!(
            name("python"),
            Some("Python 3.13 (64-bit)"),
            "manuals never match loosely"
        );
        assert_eq!(name("go"), None, "too short to match loosely");
        assert_eq!(name("Slack"), None);
        assert_eq!(name(""), None);
    }

    #[test]
    fn apps_folder_items_become_launchable_programs() {
        let known =
            |g: &str| (g == "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}").then(|| r"C:\Windows\System32".to_string());
        let calc = apps_folder_entry("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", &known).unwrap();
        assert_eq!(
            calc.launch,
            Launch::AppsFolder("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into())
        );
        assert!(calc.package.is_some());
        let cmd = apps_folder_entry(
            "Command Prompt",
            r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe",
            &known,
        )
        .unwrap();
        assert_eq!(cmd.exe.as_deref(), Some(r"C:\Windows\System32\cmd.exe"));
        let chrome = apps_folder_entry("Google Chrome", "Chrome", &known).unwrap();
        assert_eq!(chrome.launch, Launch::AppsFolder("Chrome".into()));
        assert_eq!(apps_folder_entry("Read me", r"C:\App\readme.txt", &known), None);
        assert_eq!(apps_folder_entry("Site", "https://example.com/", &known), None);
        assert_eq!(
            apps_folder_entry("X", r"{00000000-0000-0000-0000-000000000000}\x.exe", &known),
            None
        );
        assert_eq!(app_paths_key("Chrome"), Some("chrome.exe".into()));
        assert_eq!(app_paths_key(r"..\evil"), None);
        assert_eq!(app_paths_key("Google Chrome"), None);
    }

    #[test]
    fn the_target_is_known_by_name_program_and_package() {
        let image = r"C:\Program Files\WindowsApps\Microsoft.WindowsCalculator_11.2405.2.0_x64__8wekyb3d8bbwe\CalculatorApp.exe";
        let calc = well_known("calculator", &dirs()).unwrap();
        assert!(package_matches(calc.package.as_deref().unwrap(), image));
        assert!(!package_matches("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", image));
        assert!(is_target("Calculator", Some(&calc), "CalculatorApp", Some(image), None));
        assert!(
            is_target("calculatorapp", None, "CalculatorApp", Some(image), None),
            "its own name"
        );
        let notepad = well_known("notepad", &dirs()).unwrap();
        assert!(!is_target(
            "Notepad",
            Some(&notepad),
            "CalculatorApp",
            Some(image),
            None
        ));
        let edge = AppEntry::new("Microsoft Edge", Launch::AppsFolder("MSEdge".into()), None);
        let edge_image = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";
        assert!(is_target(
            "Edge",
            Some(&edge),
            "msedge",
            Some(edge_image),
            Some("Microsoft Edge")
        ));
        assert!(!is_target("Edge", Some(&edge), "msedge", Some(edge_image), None));
        assert!(is_browser(edge_image) && !is_browser(image));
        assert!(runs_as(
            &notepad,
            r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.1_x64__8wekyb3d8bbwe\Notepad\Notepad.exe"
        ));
        assert!(is_shell_window("Shell_TrayWnd") && !is_shell_window("Notepad"));
        assert_eq!(
            quoted_arg("https://example.com/?q=1"),
            Some("\"https://example.com/?q=1\"".into())
        );
        assert_eq!(quoted_arg("--evil"), None);
    }

    fn dirs() -> SystemDirs {
        SystemDirs {
            system32: r"C:\Windows\System32".into(),
            windows: r"C:\Windows".into(),
        }
    }

    /// S2: a bare name through ShellExecuteEx is looked for in the current
    /// folder first (a cloned repository with a planted notepad.exe). Every
    /// well-known app is a full path under Windows' own folders or a Store
    /// app id, or a fixed Windows activation URI.
    #[test]
    fn well_known_apps_launch_by_full_path_or_app_id_never_a_bare_name() {
        let names = [
            "notepad",
            "calculator",
            "settings",
            "sound settings",
            "recycle bin",
            "file explorer",
            "paint",
            "task manager",
            "cmd",
            "powershell",
            "terminal",
            "control panel",
            "snipping tool",
        ];
        for n in names {
            let e = well_known(n, &dirs()).unwrap_or_else(|| panic!("{n}"));
            match &e.launch {
                Launch::Shell(f) if builtin_open_uri(f) => {}
                Launch::Shell(f) => assert!(
                    f.starts_with(r"C:\Windows\System32\") || f.starts_with(r"C:\Windows\"),
                    "{n}: {f}"
                ),
                Launch::AppsFolder(id) => assert!(
                    id.contains('!') && e.package.as_deref() == Some(id.as_str()),
                    "{n}: {id}"
                ),
            }
        }
        let shell = |n: &str| match well_known(n, &dirs()).unwrap().launch {
            Launch::Shell(f) => f,
            other => panic!("{other:?}"),
        };
        assert_eq!(shell("notepad"), r"C:\Windows\System32\notepad.exe");
        assert_eq!(shell("explorer"), r"C:\Windows\explorer.exe");
        assert_eq!(shell("cmd"), r"C:\Windows\System32\cmd.exe");
        assert_eq!(
            shell("powershell"),
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
        );
        assert_eq!(shell("task manager"), r"C:\Windows\System32\Taskmgr.exe");
        assert_eq!(shell("control panel"), r"C:\Windows\System32\control.exe");
        assert_eq!(shell("sound settings"), "ms-settings:sound");
        assert_eq!(shell("recycle bin"), "shell:RecycleBinFolder");
        assert_eq!(shell("trash"), "shell:RecycleBinFolder");
        // Calculator and Terminal by their app ids; Calculator, Paint and the
        // Snipping Tool fall back to their System32 programs (Windows 10,
        // LTSC) when the Store app cannot be activated; Terminal has none.
        let calc = well_known("calc", &dirs()).unwrap();
        assert_eq!(
            calc.launch,
            Launch::AppsFolder("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into())
        );
        assert_eq!(
            store_fallback("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", &dirs()),
            Some(r"C:\Windows\System32\calc.exe".into())
        );
        let wt = well_known("windows terminal", &dirs()).unwrap();
        assert_eq!(
            wt.launch,
            Launch::AppsFolder("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into())
        );
        assert_eq!(
            store_fallback("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", &dirs()),
            None
        );
        assert_eq!(store_fallback("Evil.App_1234!App", &dirs()), None);
        // Without Windows' folders no well-known app resolves to a bare name.
        let none = SystemDirs {
            system32: String::new(),
            windows: String::new(),
        };
        for n in names {
            if let Some(e) = well_known(n, &none) {
                assert!(
                    matches!(&e.launch, Launch::AppsFolder(_))
                        || matches!(&e.launch, Launch::Shell(uri) if builtin_open_uri(uri)),
                    "{n}: {e:?}"
                );
            }
        }
    }

    #[test]
    fn settings_pages_use_only_explicit_names_and_share_the_settings_window() {
        let dirs = dirs();
        let home = well_known("Settings", &dirs).unwrap();
        assert!(!home.opens_settings_page());
        for (aliases, uri) in SETTINGS_PAGES {
            for alias in *aliases {
                assert!(well_known(alias, &dirs).is_none(), "{alias}");
                for name in [
                    format!("{alias} Settings"),
                    format!("Settings {alias}"),
                    format!("{alias} in Settings"),
                ] {
                    let entry = well_known(&name, &dirs).unwrap_or_else(|| panic!("{name}"));
                    assert_eq!(entry.launch, Launch::Shell((*uri).into()), "{name}");
                    assert_eq!(entry.exe, home.exe, "{name}");
                    assert_eq!(entry.package, home.package, "{name}");
                    assert!(entry.opens_settings_page(), "{name}");
                }
            }
        }
        for name in [
            "camera",
            "camera settings",
            "sound",
            "ms-settings:sound",
            RECYCLE_BIN_URI,
        ] {
            assert!(well_known(name, &dirs).is_none(), "{name}");
        }
    }

    #[test]
    fn start_menu_programs_are_absolute_paths() {
        let known = |_: &str| None;
        assert_eq!(apps_folder_entry("Tool", r"tools\evil.exe", &known), None);
        assert_eq!(apps_folder_entry("Tool", r"..\evil.exe", &known), None);
        assert!(apps_folder_entry("Tool", r"D:\Tools\tool.exe", &known).is_some());
    }

    /// S11b: in Private mode the model learns nothing about what is
    /// installed: a name that is not the target gets one error, whether it
    /// resolves to an app, a folder or nothing at all.
    #[test]
    fn private_open_answers_off_target_for_everything_but_the_target() {
        use heffy_client_core::open::OFF_TARGET;
        let slack = Resolved::App(entry("Slack", Some(r"C:\Slack\slack.exe")));
        let edge = Resolved::App(entry("Microsoft Edge", Some(r"C:\Edge\msedge.exe")));
        let folder = Resolved::Folder(r"C:\Users\me\Downloads".into());
        let is_edge = |e: &AppEntry| e.name == "Microsoft Edge";
        assert_eq!(private_open(true, None, &is_edge), Ok(None), "named by its own name");
        let Resolved::App(edge_app) = &edge else { unreachable!() };
        assert_eq!(private_open(false, Some(&edge), &is_edge), Ok(Some(edge_app)));
        for other in [None, Some(&slack), Some(&folder)] {
            assert_eq!(private_open(false, other, &is_edge), Err(OFF_TARGET), "{other:?}");
        }
    }

    /// S11e: a version resource's lengths are the file's to choose; a value
    /// is read only when it lies wholly inside the block, aligned.
    #[test]
    fn version_values_are_read_only_inside_their_block() {
        let block = (1000usize, 200usize); // start, length in bytes
        assert!(in_block(block, 1000, 200, 2));
        assert!(in_block(block, 1100, 100, 2));
        assert!(!in_block(block, 1100, 101, 2), "one byte past the end");
        assert!(!in_block(block, 998, 4, 2), "before the start");
        assert!(!in_block(block, 1101, 2, 2), "unaligned");
        assert!(!in_block(block, 1100, usize::MAX, 2), "an overflowing length");
        assert!(!in_block(block, 0, 0, 2), "a null pointer");
        assert!(in_block(block, 1200, 0, 2), "empty at the very end");
    }

    #[test]
    fn junk_is_by_whole_words() {
        assert!(is_junk("Uninstall Zoom") && is_junk("Python 3.13 Manuals (64-bit)") && is_junk("Zoom Website"));
        assert!(!is_junk("Helper Tool"), "help only as a whole word");
        assert!(!is_junk("Notepad"));
    }
}
