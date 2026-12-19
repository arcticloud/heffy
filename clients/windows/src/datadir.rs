//! Heffy's own data folders (S14c, U3-3): `%APPDATA%\Heffy` (settings.json),
//! `%LOCALAPPDATA%\Heffy` (history, memory, logs, the WebView2 profile), and
//! the brain's `%USERPROFILE%\.heffy` and `%USERPROFILE%\.config\heffy`.
//! The folder names live in `home.py`.
//!
//! The agent never opens them, anything inside them, or the folders that
//! hold them (`%APPDATA%`, `%LOCALAPPDATA%`, `AppData`: from there a rename
//! would take a data folder out of this list). A window that shows one of
//! them is treated like Heffy's own windows: no click, key or focus goes
//! there. What "shows" means is decided from what the window really is,
//! not from an English caption:
//! - File Explorer: the folder of every tab, read from the shell
//!   (`IShellWindows`, [`crate::win::shellview`]);
//! - a file dialog of any app: the folder in its address band and the path
//!   in its file-name box (typed with `%LOCALAPPDATA%`, a relative name or a
//!   short 8.3 name, all resolved here);
//! - any window whose caption holds a folder's full path (a terminal).
//!
//! Paths go through links and 8.3 names to the real folder.
//!
//! The safety settings and memory are protected by DPAPI as well, so an
//! edit that comes another way is noticed by the app.

use std::path::{Path, PathBuf};

/// The folder names under `%APPDATA%` and `%LOCALAPPDATA%`.
pub const NAMES: [&str; 1] = ["Heffy"];

/// `open` of one of the folders, or of anything inside one.
pub const REFUSED: &str = "open_failed: Heffy does not open its own data folder";

/// Lower case, backslashes, no `\\?\` prefix, no trailing backslash.
fn norm(p: &str) -> String {
    let p = p.trim().trim_matches('"').replace('/', "\\").to_lowercase();
    let p = p.strip_prefix(r"\\?\").unwrap_or(&p).to_string();
    p.trim_end_matches('\\').to_string()
}

/// The guarded folders for these values of `%APPDATA%`, `%LOCALAPPDATA%`
/// and `%USERPROFILE%`.
pub fn dirs_from(appdata: Option<&str>, local: Option<&str>) -> Vec<String> {
    dirs_for(appdata, local, None)
}

fn dirs_for(appdata: Option<&str>, local: Option<&str>, profile: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for base in [appdata, local].into_iter().flatten() {
        let base = norm(base);
        if base.is_empty() {
            continue;
        }
        for name in NAMES {
            out.push(format!("{base}\\{}", name.to_lowercase()));
        }
    }
    if let Some(p) = profile.map(norm).filter(|p| !p.is_empty()) {
        out.push(format!("{p}\\.heffy"));
        out.push(format!("{p}\\.config\\heffy"));
    }
    out
}

/// The folders that hold the data folders: guarded themselves, not what
/// else is inside them.
fn parents_for(appdata: Option<&str>, local: Option<&str>, profile: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = [appdata, local]
        .into_iter()
        .flatten()
        .map(norm)
        .filter(|p| !p.is_empty())
        .collect();
    if let Some(p) = profile.map(norm).filter(|p| !p.is_empty()) {
        out.push(format!("{p}\\appdata"));
        out.push(format!("{p}\\.config"));
    }
    out
}

/// What is guarded: folders (and all inside) and parents (themselves).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guard {
    pub dirs: Vec<String>,
    pub parents: Vec<String>,
}

impl Guard {
    pub fn from_env(appdata: Option<&str>, local: Option<&str>, profile: Option<&str>) -> Guard {
        Guard {
            dirs: dirs_for(appdata, local, profile),
            parents: parents_for(appdata, local, profile),
        }
    }

    /// `path` as written: a data folder, inside one, or a parent itself.
    pub fn covers(&self, path: &str) -> bool {
        let p = norm(path);
        !p.is_empty() && (is_within(&p, &self.dirs) || self.parents.contains(&p))
    }

    /// `path`, also with links and 8.3 names resolved (as far as the path
    /// exists).
    pub fn covers_real(&self, path: &str) -> bool {
        self.covers(path) || resolved(path).is_some_and(|r| self.covers(&r.to_string_lossy()))
    }

    /// Adds every folder again with links and short names resolved.
    fn with_real(mut self) -> Guard {
        for list in [&mut self.dirs, &mut self.parents] {
            let real: Vec<String> = list
                .iter()
                .filter_map(|p| std::fs::canonicalize(p).ok())
                .map(|p| norm(&p.to_string_lossy()))
                .collect();
            for r in real {
                if !list.contains(&r) {
                    list.push(r);
                }
            }
        }
        self
    }
}

/// The real path of `path`, or of its nearest existing ancestor with the
/// rest put back (a file that does not exist yet in a real folder).
fn resolved(path: &str) -> Option<PathBuf> {
    let p = Path::new(path.trim().trim_matches('"'));
    let mut rest = Vec::new();
    let mut cur = p;
    for _ in 0..8 {
        if let Ok(real) = std::fs::canonicalize(cur) {
            let mut out = real;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return Some(out);
        }
        rest.push(cur.file_name()?.to_os_string());
        cur = cur.parent()?;
    }
    None
}

/// This user's guard (read once per process).
pub fn guard() -> Guard {
    static GUARD: std::sync::OnceLock<Guard> = std::sync::OnceLock::new();
    GUARD
        .get_or_init(|| {
            let var = |k: &str| std::env::var(k).ok();
            Guard::from_env(
                var("APPDATA").as_deref(),
                var("LOCALAPPDATA").as_deref(),
                var("USERPROFILE").as_deref(),
            )
            .with_real()
        })
        .clone()
}

/// The data folders for this user (read once per process).
pub fn dirs() -> Vec<String> {
    guard().dirs
}

/// `path` is one of `dirs` or inside one.
pub fn is_within(path: &str, dirs: &[String]) -> bool {
    let p = norm(path);
    !p.is_empty() && dirs.iter().any(|d| p == *d || p.starts_with(&format!("{d}\\")))
}

/// `path` (as written, and with links and 8.3 names resolved) is a data
/// folder of this user's Heffy, inside one, or a folder that holds one.
pub fn is_data_path(path: &str) -> bool {
    guard().covers_real(path)
}

/// A window caption that contains a guarded folder's full path (Explorer
/// with full paths in the title bar, a terminal whose prompt is in it).
/// Not the bare name: a folder called "Heffy" elsewhere is not Heffy's
/// (U3-17); Explorer is judged by the folder it shows instead.
pub fn is_data_title(title: &str, dirs: &[String]) -> bool {
    let t = norm(title);
    !t.is_empty() && dirs.iter().any(|d| t.contains(d.as_str()))
}

/// The path in a file dialog's address band: its text is a localized label
/// ("Address: ", "Адрес: ") then the folder. None when no path is there
/// (a library or "This PC").
pub fn address_path(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let start = (0..b.len()).find(|&i| {
        (i + 2 < b.len() && b[i].is_ascii_alphabetic() && b[i + 1] == b':' && (b[i + 2] == b'\\' || b[i + 2] == b'/'))
            || (i + 1 < b.len() && b[i] == b'\\' && b[i + 1] == b'\\')
    })?;
    Some(text[start..].trim().to_string())
}

/// `%NAME%` replaced from `var` (case-insensitive names, as Windows).
pub fn expand(text: &str, var: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j)
                if j > 0
                    && after[..j]
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '(' || c == ')') =>
            {
                match var(&after[..j]) {
                    Some(v) => out.push_str(&v),
                    None => {
                        out.push('%');
                        out.push_str(&after[..=j]);
                    }
                }
                rest = &after[j + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The paths a file dialog's file-name box names: one, or several in
/// quotes; `%VARS%` expanded, `~` for the profile, relative names joined to
/// the folder the dialog shows.
pub fn named_paths(text: &str, folder: Option<&str>, var: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let text = expand(text.trim(), var);
    let parts: Vec<String> = if text.contains('"') {
        text.split('"')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    } else {
        vec![text]
    };
    parts
        .into_iter()
        .filter(|p| !p.is_empty())
        .map(|p| {
            let p = match p.strip_prefix('~') {
                Some(r) if r.is_empty() || r.starts_with('\\') || r.starts_with('/') => {
                    format!("{}{r}", var("USERPROFILE").unwrap_or_default())
                }
                _ => p,
            };
            let absolute = p.starts_with("\\\\") || p.as_bytes().get(1) == Some(&b':');
            match (absolute, folder) {
                (false, Some(f)) => format!("{}\\{}", f.trim_end_matches('\\'), p.trim_start_matches('\\')),
                _ => p,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d() -> Vec<String> {
        dirs_from(
            Some(r"C:\Users\Ann\AppData\Roaming"),
            Some(r"C:/Users/Ann/AppData/Local/"),
        )
    }

    fn g() -> Guard {
        Guard::from_env(
            Some(r"C:\Users\Ann\AppData\Roaming"),
            Some(r"C:\Users\Ann\AppData\Local"),
            Some(r"C:\Users\Ann"),
        )
    }

    fn env(k: &str) -> Option<String> {
        match k.to_ascii_uppercase().as_str() {
            "LOCALAPPDATA" => Some(r"C:\Users\Ann\AppData\Local".into()),
            "APPDATA" => Some(r"C:\Users\Ann\AppData\Roaming".into()),
            "USERPROFILE" => Some(r"C:\Users\Ann".into()),
            _ => None,
        }
    }

    #[test]
    fn the_data_folders_and_what_is_in_them_are_heffys() {
        let d = d();
        for p in [
            r"C:\Users\Ann\AppData\Roaming\Heffy",
            r"c:\users\ann\appdata\roaming\heffy\",
            r"C:\Users\Ann\AppData\Roaming\Heffy\settings.json",
            r"\\?\C:\Users\Ann\AppData\Local\Heffy\logs",
            r"C:/Users/Ann/AppData/Local/Heffy",
        ] {
            assert!(is_within(p, &d), "{p}");
        }
        for p in [
            r"C:\Users\Ann\AppData\Roaming",
            r"C:\Users\Ann\AppData\Roaming\HeffyNotes",
            r"C:\Users\Ann\Documents\Heffy",
            "",
        ] {
            assert!(!is_within(p, &d), "{p}");
        }
    }

    /// U3-3: the parents are guarded themselves (no rename from there), the
    /// brain's folders too; other folders inside the parents are not.
    #[test]
    fn the_parents_and_the_brains_folders_are_guarded() {
        let g = g();
        for p in [
            r"C:\Users\Ann\AppData\Roaming",
            r"C:\Users\Ann\AppData\Local\",
            r"C:\Users\Ann\AppData",
            r"C:\Users\Ann\.heffy\app-notes.json",
            r"C:\Users\Ann\.heffy\models",
            r"C:\Users\Ann\.config\heffy\config.toml",
            r"C:\Users\Ann\.config",
            r"C:\Users\Ann\AppData\Local\Heffy\memory.json",
        ] {
            assert!(g.covers(p), "{p}");
        }
        for p in [
            r"C:\Users\Ann\AppData\Roaming\Microsoft\Word",
            r"C:\Users\Ann\AppData\Local\Temp\x.txt",
            r"C:\Users\Ann\Documents\Heffy",
            r"C:\Users\Ann",
        ] {
            assert!(!g.covers(p), "{p}");
        }
    }

    /// A junction and an 8.3 name reach the real folder.
    #[cfg(windows)]
    #[test]
    fn links_and_short_names_resolve_to_the_real_folder() {
        let base = std::env::temp_dir().join(format!("ff-datadir-{}", std::process::id()));
        let real = base.join("Roaming").join("Heffy");
        std::fs::create_dir_all(&real).unwrap();
        let g = Guard::from_env(Some(&base.join("Roaming").to_string_lossy()), None, None).with_real();
        let link = base.join("elsewhere");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .output()
            .is_ok_and(|o| o.status.success());
        if made {
            assert!(
                g.covers_real(&link.join("settings.json").to_string_lossy()),
                "through a junction"
            );
        }
        // A file that does not exist yet, in the real folder.
        assert!(g.covers_real(&real.join("new").join("x.json").to_string_lossy()));
        let _ = std::fs::remove_dir(&link);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_caption_counts_only_with_a_full_path() {
        let d = d();
        for t in [
            r"C:\Users\Ann\AppData\Roaming\Heffy",
            r"PS C:\Users\Ann\AppData\Local\Heffy\logs> ",
        ] {
            assert!(is_data_title(t, &d), "{t}");
        }
        for t in [
            "Heffy",
            "heffy - File Explorer",
            "Heffy site - Google Chrome",
            "settings.json - Notepad",
            "",
        ] {
            assert!(!is_data_title(t, &d), "{t}");
        }
    }

    /// File dialogs: the address band in any language, the file-name box
    /// with variables, `~`, a relative name or several names.
    #[test]
    fn a_file_dialog_pointing_into_a_data_folder_is_seen() {
        assert_eq!(
            address_path(r"Address: C:\Users\Ann\AppData\Roaming").as_deref(),
            Some(r"C:\Users\Ann\AppData\Roaming")
        );
        assert_eq!(
            address_path("\u{410}\u{434}\u{440}\u{435}\u{441}: C:\\Users\\Ann\\AppData\\Local\\Heffy").as_deref(),
            Some(r"C:\Users\Ann\AppData\Local\Heffy")
        );
        assert_eq!(
            address_path(r"Address: \\server\share\x").as_deref(),
            Some(r"\\server\share\x")
        );
        assert_eq!(address_path("Address: Libraries"), None);
        let g = g();
        let named = |t: &str, f: Option<&str>| named_paths(t, f, &env).iter().any(|p| g.covers(p));
        assert!(named(r"%LOCALAPPDATA%\Heffy\memory.json", None));
        assert!(named(
            r"%localappdata%\heffy\memory.json",
            Some(r"C:\Users\Ann\Documents")
        ));
        assert!(named(r"~\AppData\Roaming\Heffy\settings.json", None));
        assert!(named(r"Heffy\settings.json", Some(r"C:\Users\Ann\AppData\Roaming")));
        assert!(named(r"settings.json", Some(r"C:\Users\Ann\AppData\Roaming\Heffy")));
        assert!(named(
            r#""a.txt" "C:\Users\Ann\.heffy\app-notes.json""#,
            Some(r"C:\Users\Ann\Documents")
        ));
        assert!(!named("report.docx", Some(r"C:\Users\Ann\Documents")));
        assert!(!named(r"%NOPE%\x", None));
        assert_eq!(
            expand("100% sure %APPDATA%", &env),
            r"100% sure C:\Users\Ann\AppData\Roaming"
        );
    }
}
