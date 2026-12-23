//! Settings at `%APPDATA%\Heffy\settings.json`. Work package C.
//!
//! Saved atomically (a temp file in the same folder, then a rename over the
//! old one), so a crash mid-save leaves the old file or the new one, never
//! half of one. Fields a newer or older version wrote are ignored, missing
//! ones get their defaults. A file that is not JSON at all is kept as
//! `settings.json.bad` and the app starts from the defaults.
#![allow(dead_code)]

use crate::contracts::Settings;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const FILE: &str = "settings.json";

/// `%APPDATA%\Heffy` (created when something is saved).
pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Heffy")
}

/// `%LOCALAPPDATA%\Heffy`: what stays on this PC and never roams with the
/// profile (history.json, memory.json, logs, the WebView2 profile).
pub fn local_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Heffy")
}

/// Moves `name` from `from` to `to` once: only when `to` has no such file
/// yet and `from` has one. A rename where it can, else a copy and then the
/// old file removed. True when the file moved.
pub fn move_once(from: &Path, to: &Path, name: &str) -> bool {
    let (src, dst) = (from.join(name), to.join(name));
    if src == dst || dst.exists() || !src.is_file() {
        return false;
    }
    if std::fs::create_dir_all(to).is_err() {
        return false;
    }
    if std::fs::rename(&src, &dst).is_ok() {
        return true;
    }
    std::fs::copy(&src, &dst).is_ok() && std::fs::remove_file(&src).is_ok()
}

pub fn load() -> Settings {
    load_from(&data_dir())
}

pub fn save(s: &Settings) -> Result<(), String> {
    save_to(&data_dir(), s)
}

/// The settings and whether a settings file exists. The safety fields'
/// own copy is in Credential Manager ([`crate::seal`]).
pub fn load_present(dir: &Path) -> (Settings, bool) {
    let path = dir.join(FILE);
    let exists = path.is_file();
    (read_json(&path).unwrap_or_default(), exists)
}

/// The settings, the file's raw JSON document and whether a settings file
/// exists. The schema version is read from the raw document before any
/// repair: a document from a newer schema is never moved aside, and a known
/// field whose type a newer schema changed leaves the session with the
/// defaults instead of repairing the file. `keep_malformed` is true when
/// the protected copy is from a newer schema: that session is read-only, so
/// a damaged file is left exactly as it is and not moved to `.bad`.
pub fn load_start(dir: &Path, keep_malformed: bool) -> (Settings, Option<serde_json::Value>, bool) {
    let path = dir.join(FILE);
    let exists = path.is_file();
    let Ok(bytes) = std::fs::read(&path) else {
        return (Settings::default(), None, exists);
    };
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let Ok(raw) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        if !keep_malformed {
            set_aside(&path);
        }
        return (Settings::default(), None, exists);
    };
    let settings = match serde_json::from_value::<Settings>(raw.clone()) {
        Ok(s) => s,
        Err(_) if crate::settings_migrate::version_of(&raw) > crate::settings_migrate::CURRENT => Settings::default(),
        Err(_) => {
            if !keep_malformed {
                set_aside(&path);
            }
            Settings::default()
        }
    };
    (settings, Some(raw), exists)
}

pub fn load_from(dir: &Path) -> Settings {
    read_json(&dir.join(FILE)).unwrap_or_default()
}

pub fn save_to(dir: &Path, s: &Settings) -> Result<(), String> {
    write_json(&dir.join(FILE), s)
}

/// Reads JSON at `path`. None when there is no file (or it cannot be read);
/// a file that does not parse is moved aside to `<name>.bad` first.
pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes); // a BOM from Notepad
    match serde_json::from_slice(bytes) {
        Ok(v) => Some(v),
        Err(_) => {
            set_aside(path);
            None
        }
    }
}

/// Moves a damaged file to `<name>.bad` (replacing an older one), so the
/// user's data is not lost and the next save does not overwrite it.
pub(crate) fn set_aside(path: &Path) {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    let _ = std::fs::rename(path, PathBuf::from(bad));
}

/// Pretty JSON, written to a temp file next to `path` and renamed over it.
pub(crate) fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    write_atomic(path, &json)
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("no folder for the file")?;
    let name = path.file_name().ok_or("no file name")?.to_string_lossy();
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        // On Windows this is MoveFileExW with MOVEFILE_REPLACE_EXISTING.
        std::fs::rename(&tmp, path)
    })();
    result.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot save {}: {e}", path.display())
    })
}

#[cfg(test)]
pub(crate) fn temp_dir(tag: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    // Windows' clock moves in 100 ns steps: two tests at once could get the
    // same folder and race on its files. The counter keeps them apart.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("heffy-app-{tag}-{}-{nonce}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults_and_save_round_trips() {
        let dir = temp_dir("settings");
        assert_eq!(load_from(&dir), Settings::default());
        let mut s = Settings {
            provider: "openai:gpt-5.5".into(),
            voice_local: true,
            speech_model: Some("parakeet:v3".into()),
            ..Default::default()
        };
        save_to(&dir, &s).unwrap();
        assert_eq!(load_from(&dir), s);
        // Saving again replaces the file; no temp files are left behind.
        s.mode = "drive".into();
        save_to(&dir, &s).unwrap();
        assert_eq!(load_from(&dir), s);
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [std::ffi::OsString::from(FILE)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// settings.json carries the overlay switch as `see_heffy`.
    #[test]
    fn the_file_carries_the_heffy_name() {
        let dir = temp_dir("settings-renamed");
        std::fs::write(dir.join(FILE), "{\"see_heffy\": true, \"mode\": \"guide\"}").unwrap();
        let s = load_from(&dir);
        assert!(s.see_heffy);
        assert_eq!(s.mode, "guide");
        save_to(&dir, &s).unwrap();
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(text.contains("\"see_heffy\": true"), "{text}");
        assert!(load_from(&dir).see_heffy);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        let dir = temp_dir("settings-partial");
        std::fs::write(
            dir.join(FILE),
            "\u{feff}{\"mode\": \"guide\", \"from_the_future\": [1, 2], \"countdown\": 3}",
        )
        .unwrap();
        let s = load_from(&dir);
        assert_eq!(s.mode, "guide");
        assert_eq!(s.countdown, 3.0);
        assert_eq!(s.provider, Settings::default().provider);
        assert!(!dir.join("settings.json.bad").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Settings > Appearance: an older file without the two fields loads
    /// the defaults; a value this build does not know (a newer build's, a
    /// hand edit, a wrong type) loads as the default without setting the
    /// file aside, and the other settings in it are kept.
    #[test]
    fn text_size_and_font_load_or_fall_back_to_the_default() {
        let dir = temp_dir("settings-look");
        std::fs::write(dir.join(FILE), "{\"mode\": \"guide\", \"companion\": \"paper-arrow\"}").unwrap();
        let s = load_from(&dir);
        assert_eq!((s.text_size.as_str(), s.font.as_str()), ("default", "system"));
        assert_eq!(s.companion, "paper-arrow");
        for (size, font) in [
            ("xlarge", "lexend"),
            ("small", "atkinson"),
            ("large", "source-sans"),
            ("default", "system"),
        ] {
            std::fs::write(
                dir.join(FILE),
                format!("{{\"mode\": \"guide\", \"text_size\": \"{size}\", \"font\": \"{font}\"}}"),
            )
            .unwrap();
            let s = load_from(&dir);
            assert_eq!((s.text_size.as_str(), s.font.as_str()), (size, font));
            save_to(&dir, &s).unwrap();
            assert_eq!(load_from(&dir), s, "round trip");
        }
        for bad in [
            "\"huge\"",
            "\"Lexend\"",
            "3",
            "null",
            "[1]",
            "{\"a\": 1}",
            "\"../x.ttf\"",
        ] {
            std::fs::write(
                dir.join(FILE),
                format!("{{\"mode\": \"guide\", \"text_size\": {bad}, \"font\": {bad}}}"),
            )
            .unwrap();
            let s = load_from(&dir);
            assert_eq!((s.text_size.as_str(), s.font.as_str()), ("default", "system"), "{bad}");
            assert_eq!(s.mode, "guide", "{bad}: the rest of the file is kept");
            assert!(!dir.join("settings.json.bad").exists(), "{bad}: not set aside");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Settings > System > App language: an older file without the field
    /// loads `auto`; `en` and `ru` round-trip; a value this build does not
    /// know (a newer build's, a hand edit, a wrong type) loads as `auto`
    /// without setting the file aside, and the other settings in it are kept.
    #[test]
    fn ui_language_loads_or_falls_back_to_auto() {
        let dir = temp_dir("settings-lang");
        std::fs::write(dir.join(FILE), "{\"mode\": \"guide\", \"companion\": \"paper-arrow\"}").unwrap();
        let s = load_from(&dir);
        assert_eq!(s.ui_language, "auto");
        assert_eq!(s.companion, "paper-arrow");
        for lang in ["ru", "en"] {
            std::fs::write(
                dir.join(FILE),
                format!("{{\"mode\": \"guide\", \"ui_language\": \"{lang}\"}}"),
            )
            .unwrap();
            let s = load_from(&dir);
            assert_eq!(s.ui_language, lang);
            save_to(&dir, &s).unwrap();
            assert_eq!(load_from(&dir), s, "round trip");
        }
        for bad in ["\"huge\"", "\"RU\"", "3", "null", "[1]", "{\"a\": 1}"] {
            std::fs::write(
                dir.join(FILE),
                format!("{{\"mode\": \"guide\", \"ui_language\": {bad}}}"),
            )
            .unwrap();
            let s = load_from(&dir);
            assert_eq!(s.ui_language, "auto", "{bad}");
            assert_eq!(s.mode, "guide", "{bad}: the rest of the file is kept");
            assert!(!dir.join("settings.json.bad").exists(), "{bad}: not set aside");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 026-L8-crash-client: crash reports are off in an older file without
    /// the field and round-trip once the person turns them on.
    #[test]
    fn crash_reports_loads_off_from_an_older_file_and_round_trips() {
        let dir = temp_dir("settings-crash");
        std::fs::write(dir.join(FILE), "{\"mode\": \"guide\"}").unwrap();
        let s = load_from(&dir);
        assert!(!s.crash_reports);
        let on = Settings {
            crash_reports: true,
            ..s
        };
        save_to(&dir, &on).unwrap();
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(text.contains("\"crash_reports\": true"), "{text}");
        assert!(load_from(&dir).crash_reports);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_corrupt_file_is_kept_as_bad_and_defaults_load() {
        let dir = temp_dir("settings-bad");
        std::fs::write(dir.join(FILE), b"{\"mode\": \"gui").unwrap();
        assert_eq!(load_from(&dir), Settings::default());
        assert_eq!(
            std::fs::read(dir.join("settings.json.bad")).unwrap(),
            b"{\"mode\": \"gui"
        );
        assert!(!dir.join(FILE).exists());
        // A wrong type is as bad as broken JSON.
        std::fs::write(dir.join(FILE), b"{\"countdown\": \"soon\"}").unwrap();
        assert_eq!(load_from(&dir), Settings::default());
        assert_eq!(
            std::fs::read(dir.join("settings.json.bad")).unwrap(),
            b"{\"countdown\": \"soon\"}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
