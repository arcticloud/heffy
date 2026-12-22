//! The safety settings, kept where a text editor cannot reach them (S14c,
//! U3-2, U3-5, U3-12, U3-13).
//!
//! `settings.json` is a plain file the agent could edit without touching a
//! Heffy window (Explorer and Notepad in Drive mode): "Ask before risky
//! actions" off, Drive allowed, another model, the model seeing Heffy. So
//! the values of every field that changes what Heffy does or sends
//! ([`Safety`]) are also kept in Windows Credential Manager
//! (`<service>/SETTINGS_SAFETY`), as a DPAPI blob of this Windows user
//! ([`crate::protect`]). The file is a copy for those fields.
//!
//! At start:
//! - the copy in Credential Manager is read: its values win. A file that
//!   says otherwise was changed outside Heffy; the panel names the fields
//!   and the file is written back. An older copy of the file (a backup) is
//!   no rollback: the stored values are always the last ones set in Heffy.
//! - the copy is missing (first start of this version, or removed in
//!   Credential Manager) or unreadable (edited by hand there, or Windows
//!   could not read it): Heffy never trusts the file silently. It runs with
//!   the safer value of every field ([`restrictive`]) and the panel asks
//!   "Keep the values from your settings file?", which a real click
//!   answers. Until then the file is not rewritten: a failed read destroys
//!   nothing.
//!   A file with nothing beyond the defaults (a first start) needs no
//!   question: the defaults are what a new install gets anyway.
#![allow(dead_code)]

use crate::contracts::{Settings, Shortcut};
use serde::{Deserialize, Serialize};

/// Credential Manager target name after `<service>/`.
pub const TARGET: &str = "SETTINGS_SAFETY";
/// The HMAC key of the previous scheme; removed once the copy is written.
pub const LEGACY_TARGET: &str = "SETTINGS_SEAL";
/// DPAPI label of the copy.
const LABEL: &str = "heffy settings safety v1";
/// The longest Credential Manager keeps (5 * 512 bytes).
const MAX_BLOB: usize = 2560;

/// The fields that change what Heffy does on the screen, what it sends and
/// to whom, and what the person sees of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Safety {
    pub confirm_risky: bool,
    pub drive_consent: bool,
    pub mode: String,
    pub provider: String,
    pub decider: String,
    pub live_provider: String,
    pub brain_url: String,
    pub auto_start_brain: bool,
    #[serde(rename = "see_heffy")]
    pub see_heffy: bool,
    pub capture_mode: String,
    pub private_app: Option<String>,
    pub disclosure_accepted: bool,
    pub stt: String,
    pub voice_local: bool,
    pub speech_model: Option<String>,
    pub memory_enabled: bool,
    // U3-13: where spoken replies go, whether the companion (and with it the
    // confirmation pill's sign that the agent acts) shows, how long a
    // question waits, when the microphone opens and which one, and drawings.
    pub voice_on: bool,
    pub voice_engine: String,
    pub show_buddy: bool,
    pub countdown: f64,
    pub talk_shortcut: Shortcut,
    pub open_shortcut: Shortcut,
    pub microphone_id: Option<String>,
    pub drawing_on: bool,
    /// Older protected records predate this choice. Require a new opt-in.
    #[serde(default)]
    pub launch_at_login: bool,
    /// The installer run whose sign-in choice was sealed; see Settings.
    #[serde(default)]
    pub installer_stamp: Option<String>,
    // S18: the wake word. Turned on, another name or a higher sensitivity,
    // the microphone listens for more; the chime is the sign that it records
    // a request. A record from before the wake word joined it reads these
    // as off, the default name, normal and the chime on.
    #[serde(default)]
    pub wake_on: bool,
    #[serde(default = "wake_word_default")]
    pub wake_word: String,
    #[serde(default = "wake_sensitivity_default")]
    pub wake_sensitivity: String,
    #[serde(
        default = "crate::contracts::talk_idle_default",
        deserialize_with = "crate::contracts::talk_idle_or_default"
    )]
    pub talk_idle_s: u32,
    #[serde(default = "chime_default")]
    pub wake_chime: bool,
    /// Where a custom (openai-compatible) planner is: frames and its key go
    /// there. A record from before custom endpoints reads it as none.
    #[serde(default)]
    pub provider_base_url: String,
    /// Your own speech server (`custom-stt`): where the voice goes. A record
    /// from before it reads as none.
    #[serde(default)]
    pub stt_base_url: String,
    /// 0.2.5: the acting default was applied once (see `Settings`). A record
    /// from before reads false, so the migration runs once for it.
    #[serde(default)]
    pub acting_default: bool,
    /// 0.2.6: send an anonymous crash report after a crash (ADR 0003). Off by
    /// default and sealed here, so an edit of settings.json or the brain
    /// cannot turn it on. A record from before reads false.
    #[serde(default)]
    pub crash_reports: bool,
    /// The settings schema version the record was written at
    /// (`settings_migrate`). A record from before 0.2.6 reads 0: version 1.
    #[serde(default)]
    pub schema_version: u32,
}

fn wake_word_default() -> String {
    crate::contracts::WAKE_WORD_DEFAULT.into()
}

fn wake_sensitivity_default() -> String {
    "normal".into()
}

fn chime_default() -> bool {
    true
}

impl Safety {
    pub fn of(s: &Settings) -> Safety {
        Safety {
            confirm_risky: s.confirm_risky,
            drive_consent: s.drive_consent,
            mode: s.mode.clone(),
            provider: s.provider.clone(),
            decider: s.decider.clone(),
            live_provider: s.live_provider.clone(),
            brain_url: s.brain_url.clone(),
            auto_start_brain: s.auto_start_brain,
            see_heffy: s.see_heffy,
            capture_mode: s.capture_mode.clone(),
            private_app: s.private_app.clone(),
            disclosure_accepted: s.disclosure_accepted,
            stt: s.stt.clone(),
            voice_local: s.voice_local,
            speech_model: s.speech_model.clone(),
            memory_enabled: s.memory_enabled,
            voice_on: s.voice_on,
            voice_engine: s.voice_engine.clone(),
            show_buddy: s.show_buddy,
            countdown: s.countdown,
            talk_shortcut: s.talk_shortcut,
            open_shortcut: s.open_shortcut,
            microphone_id: s.microphone_id.clone(),
            drawing_on: s.drawing_on,
            launch_at_login: s.launch_at_login,
            installer_stamp: s.installer_stamp.clone(),
            wake_on: s.wake_on,
            wake_word: s.wake_word.clone(),
            wake_sensitivity: s.wake_sensitivity.clone(),
            talk_idle_s: crate::contracts::valid_talk_idle(s.talk_idle_s),
            wake_chime: s.wake_chime,
            provider_base_url: s.provider_base_url.clone(),
            stt_base_url: s.stt_base_url.clone(),
            acting_default: s.acting_default,
            crash_reports: s.crash_reports,
            schema_version: s.schema_version,
        }
    }

    /// `s` with these values.
    pub fn apply(&self, s: &Settings) -> Settings {
        let c = self.clone();
        Settings {
            confirm_risky: c.confirm_risky,
            drive_consent: c.drive_consent,
            mode: c.mode,
            provider: c.provider,
            decider: c.decider,
            live_provider: c.live_provider,
            brain_url: c.brain_url,
            auto_start_brain: c.auto_start_brain,
            see_heffy: c.see_heffy,
            capture_mode: c.capture_mode,
            private_app: c.private_app,
            disclosure_accepted: c.disclosure_accepted,
            stt: c.stt,
            voice_local: c.voice_local,
            speech_model: c.speech_model,
            memory_enabled: c.memory_enabled,
            voice_on: c.voice_on,
            voice_engine: c.voice_engine,
            show_buddy: c.show_buddy,
            countdown: c.countdown,
            talk_shortcut: c.talk_shortcut,
            open_shortcut: c.open_shortcut,
            microphone_id: c.microphone_id,
            drawing_on: c.drawing_on,
            launch_at_login: c.launch_at_login,
            installer_stamp: c.installer_stamp,
            wake_on: c.wake_on,
            wake_word: c.wake_word,
            wake_sensitivity: c.wake_sensitivity,
            talk_idle_s: c.talk_idle_s,
            wake_chime: c.wake_chime,
            provider_base_url: c.provider_base_url,
            stt_base_url: c.stt_base_url,
            acting_default: c.acting_default,
            crash_reports: c.crash_reports,
            schema_version: c.schema_version,
            ..s.clone()
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// 0.2.5: Heffy does the task by default. A profile with a protected copy
/// that agreed to screen sharing and sits on the 0.2.4 default (Background
/// with no app picked) is moved once to Drive with its consent: its setup,
/// where "Do it for me" was the recommended answer, stands for the OK. Only
/// sealed values decide this (the settings file can be edited by anyone, so
/// `onboarded` and `start_mode_chosen` are not read). A deliberate Dry run,
/// Guide, Background in a picked app or Drive stay. `None`: nothing to
/// change. The returned settings carry `acting_default`, so it never runs
/// again.
pub fn acting_default(s: &Settings) -> Option<Settings> {
    if s.acting_default {
        return None;
    }
    let mut n = s.clone();
    n.acting_default = true;
    if s.disclosure_accepted && !s.drive_consent && s.mode.trim() == "background" {
        let picked_app =
            s.capture_mode.trim() == "private" && s.private_app.as_deref().is_some_and(|a| !a.trim().is_empty());
        if !picked_app {
            n.mode = "drive".into();
            n.drive_consent = true;
            n.start_mode_chosen = true;
        }
    }
    Some(n)
}

/// 0.2.6: picking Drive is the OK. A profile whose mode is Drive without
/// the separate consent flag (what 0.2.5 -> 0.2.6 left on the owner's PC)
/// gets the consent, so no session is turned into Dry run. Any other mode is
/// left alone. `None`: nothing to change.
pub fn drive_means_consent(s: &Settings) -> Option<Settings> {
    if s.mode.trim() != "drive" || s.drive_consent {
        return None;
    }
    let mut n = s.clone();
    n.drive_consent = true;
    n.start_mode_chosen = true;
    Some(n)
}

/// Planners that run on this PC: kept by [`restrictive`], every other one
/// (a cloud model, one through a subscription CLI, an endpoint anywhere) is
/// dropped until the person picks again.
const ON_THIS_PC: &[&str] = &["local", "heuristic", "none", "fake", "ollama", "lmstudio"];

pub fn on_this_pc(spec: &str) -> bool {
    let vendor = spec
        .split_once(':')
        .map_or(spec, |(v, _)| v)
        .trim()
        .to_ascii_lowercase();
    ON_THIS_PC.contains(&vendor.as_str())
}

/// The safer value of every safety field (U3-5): nothing new goes to a
/// cloud provider, nothing more of the screen is shared, the agent does not
/// act, confirmations are on and visible, memory is off. Never a default
/// that sends more than `s` did.
pub fn restrictive(s: &Settings) -> Settings {
    let d = Settings::default();
    let local_speech = s.voice_local && s.speech_model.as_deref().is_some_and(on_this_pc_speech);
    Settings {
        confirm_risky: true,
        drive_consent: false,
        mode: "dry-run".into(),
        provider: if on_this_pc(&s.provider) {
            s.provider.clone()
        } else {
            String::new()
        },
        // Only a planner on this PC is kept, and none of those reads it.
        provider_base_url: String::new(),
        decider: if on_this_pc(&s.decider) {
            s.decider.clone()
        } else {
            "local".into()
        },
        live_provider: String::new(),
        brain_url: d.brain_url.clone(),
        auto_start_brain: true,
        see_heffy: false,
        // Private with no app chosen: nothing is shared until the person
        // picks one (connect refuses Private without an app).
        capture_mode: "private".into(),
        private_app: None,
        disclosure_accepted: false,
        stt: String::new(),
        stt_base_url: String::new(),
        voice_local: local_speech,
        speech_model: if local_speech { s.speech_model.clone() } else { None },
        memory_enabled: false,
        voice_on: false,
        voice_engine: "system".into(),
        show_buddy: true,
        countdown: clamp_countdown(s.countdown).min(d.countdown),
        talk_shortcut: d.talk_shortcut,
        open_shortcut: d.open_shortcut,
        microphone_id: None,
        drawing_on: false,
        launch_at_login: false,
        installer_stamp: s.installer_stamp.clone(),
        wake_on: false,
        wake_word: d.wake_word.clone(),
        wake_sensitivity: d.wake_sensitivity.clone(),
        wake_chime: true,
        // Crash reports are opt-in: the safer value never sends one.
        crash_reports: false,
        ..s.clone()
    }
}

/// Speech models that run on this PC.
fn on_this_pc_speech(spec: &str) -> bool {
    let vendor = spec
        .split_once(':')
        .map_or(spec, |(v, _)| v)
        .trim()
        .to_ascii_lowercase();
    matches!(
        vendor.as_str(),
        "parakeet" | "canary" | "gigaam" | "whisper" | "whisper-local" | "nemotron"
    )
}

/// A confirmation waits 3 to 60 s (U3-13): long enough to read, never a
/// pill that stays for an hour. A missing or nonsense value is 12 s.
pub fn clamp_countdown(c: f64) -> f64 {
    if c.is_finite() { c.clamp(3.0, 60.0) } else { 12.0 }
}

/// What Credential Manager gave for the copy.
#[derive(Clone, Debug, PartialEq)]
pub enum Stored {
    Found(String),
    /// No such credential.
    Missing,
    /// A credential that is not Heffy's copy (edited by hand, damaged), or
    /// Windows could not read it.
    Failed(String),
}

/// Why the start-up question is asked.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Missing,
    Unreadable(String),
}

/// One field the question names: its value in the file and what Heffy
/// uses until the person answers.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub name: &'static str,
    pub file: String,
    pub now: String,
}

/// What the start-up check decided (made once at start: its size does
/// not matter).
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Start {
    /// Run with `settings`. `write`: store them (copy and file) now.
    /// `notice`: the file was changed outside Heffy and these fields were
    /// put back.
    Use {
        settings: Settings,
        write: bool,
        notice: Option<String>,
    },
    /// Run with `running` (the safer values) and ask whether to keep
    /// `file`'s. Nothing is written until then.
    Ask {
        running: Settings,
        file: Settings,
        why: Why,
    },
}

/// Decodes one stored copy. A copy from a schema newer than this build
/// (`schema_version` above [`crate::settings_migrate::CURRENT`]) may carry
/// fields this build does not know: they are dropped and the known
/// protected fields are still validated strictly. Every known schema version
/// is decoded strictly, unknown fields included.
pub fn decode_copy(json: &str) -> Result<Safety, Why> {
    let unreadable = || Why::Unreadable("the stored copy is not one Heffy wrote".into());
    let value: serde_json::Value = serde_json::from_str(json).map_err(|_| unreadable())?;
    if crate::settings_migrate::version_of(&value) > crate::settings_migrate::CURRENT {
        let known = serde_json::to_value(Safety::of(&Settings::default())).map_err(|_| unreadable())?;
        let known_keys: Vec<String> = known
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        let Some(mut object) = value.as_object().cloned() else {
            return Err(unreadable());
        };
        object.retain(|key, _| known_keys.contains(key));
        serde_json::from_value::<Safety>(serde_json::Value::Object(object)).map_err(|_| unreadable())
    } else {
        serde_json::from_str::<Safety>(json).map_err(|_| unreadable())
    }
}

/// Two protected records hold the same values: the schema stamp is not a
/// safety value and never counts as the file being changed outside Heffy.
fn same_protected(a: &Safety, b: &Safety) -> bool {
    let mut a = a.clone();
    let mut b = b.clone();
    a.schema_version = 0;
    b.schema_version = 0;
    a == b
}

/// Decide at start from the file (`exists`: there is one) and the copy.
pub fn start(file: &Settings, exists: bool, stored: Stored) -> Start {
    // 026-L8-crash-client: the crash-report opt-in never comes from the
    // unsealed settings file. Discard that flag before recovery comparisons
    // so it can neither trigger the recovery question nor be restored by
    // "Keep the file's values"; only setup or Settings > Privacy opt in.
    let mut clean_file = file.clone();
    clean_file.crash_reports = false;
    let file = &clean_file;
    let stored = match stored {
        Stored::Found(json) => decode_copy(&json),
        Stored::Missing => Err(Why::Missing),
        Stored::Failed(e) => Err(Why::Unreadable(e)),
    };
    match stored {
        Ok(safety) => {
            let settings = safety.apply(file);
            let notice =
                (exists && !same_protected(&Safety::of(file), &safety)).then(|| notice(&changes(file, &settings)));
            Start::Use {
                write: notice.is_some(),
                settings,
                notice,
            }
        }
        Err(why) => {
            let running = restrictive(file);
            let at_default = same_protected(&Safety::of(file), &Safety::of(&Settings::default()));
            if why == Why::Missing && !exists {
                // File presence and reading are separate operations. Only
                // compiled defaults can initialize a brand new profile: a new
                // install's, with the wake word on (an existing install keeps
                // its own choice: it has a file or a copy).
                Start::Use {
                    settings: Settings::new_install(),
                    write: true,
                    notice: None,
                }
            } else if why == Why::Missing && at_default {
                Start::Use {
                    settings: file.clone(),
                    write: true,
                    notice: None,
                }
            } else if same_protected(&Safety::of(file), &Safety::of(&running)) {
                // Nothing to give up: run as the file says, write nothing
                // (a copy that could not be read is left for the next start).
                Start::Use {
                    settings: running,
                    write: why == Why::Missing,
                    notice: None,
                }
            } else {
                Start::Ask {
                    running,
                    file: file.clone(),
                    why,
                }
            }
        }
    }
}

fn on_off(b: bool) -> String {
    if b { "on".into() } else { "off".into() }
}

fn shortcut(k: &Shortcut) -> String {
    let mut s = String::new();
    for (on, name) in [(k.ctrl, "Ctrl+"), (k.alt, "Alt+"), (k.shift, "Shift+"), (k.win, "Win+")] {
        if on {
            s.push_str(name);
        }
    }
    match k.vk {
        0x20 => s.push_str("Space"),
        0x30..=0x39 | 0x41..=0x5A => s.push(char::from(k.vk as u8)),
        vk => s.push_str(&format!("key {vk:#04x}")),
    }
    s
}

fn or_none(v: &str, none: &str) -> String {
    if v.trim().is_empty() { none.into() } else { v.into() }
}

/// Each safety field as a person reads it.
fn shown(s: &Settings) -> Vec<(&'static str, String)> {
    let shares = match (s.capture_mode.trim(), s.private_app.as_deref()) {
        ("private", Some(a)) if !a.trim().is_empty() => format!("only {a}"),
        ("private", _) => "nothing until you pick an app".into(),
        _ => "the whole screen".into(),
    };
    let speech = if s.voice_local {
        format!("on this PC ({})", s.speech_model.as_deref().unwrap_or("no model"))
    } else if s.stt.trim().starts_with("custom-stt") {
        format!("{} at {}", s.stt.trim(), or_none(&s.stt_base_url, "no address"))
    } else {
        or_none(&s.stt, "off until you pick one")
    };
    let wake = if s.wake_on {
        format!(
            "on, \u{201C}{}\u{201D}, {} sensitivity",
            s.wake_word.trim(),
            s.wake_sensitivity.trim()
        )
    } else {
        "off".into()
    };
    let spoken = if !s.voice_on {
        "off".to_string()
    } else if s.voice_engine == "system" {
        "Windows voices".into()
    } else {
        s.voice_engine.clone()
    };
    vec![
        ("\u{201C}Ask before risky actions\u{201D}", on_off(s.confirm_risky)),
        ("Drive allowed", on_off(s.drive_consent)),
        ("Mode", s.mode.clone()),
        ("Model", or_none(&s.provider, "none until you pick one")),
        ("Custom model address", or_none(&s.provider_base_url, "none")),
        ("Decision model", s.decider.clone()),
        ("Live model", or_none(&s.live_provider, "off")),
        (
            "Brain",
            format!(
                "{}{}",
                s.brain_url,
                if s.auto_start_brain {
                    ""
                } else {
                    " (not started by Heffy)"
                }
            ),
        ),
        ("The model sees Heffy", on_off(s.see_heffy)),
        ("What Heffy shares", shares),
        ("Screen sharing agreed", on_off(s.disclosure_accepted)),
        ("Speech recognition", speech),
        ("Memory", on_off(s.memory_enabled)),
        ("Spoken replies", spoken),
        ("Companion", if s.show_buddy { "shown".into() } else { "hidden".into() }),
        ("Countdown", format!("{} s", s.countdown)),
        ("Talk shortcut", shortcut(&s.talk_shortcut)),
        ("Open-panel shortcut", shortcut(&s.open_shortcut)),
        (
            "Microphone",
            s.microphone_id.clone().unwrap_or_else(|| "default".into()),
        ),
        ("Drawings", on_off(s.drawing_on)),
        ("Open Heffy when I sign in", on_off(s.launch_at_login)),
        ("Wake word", wake),
        ("Keep listening after the last phrase", format!("{} s", s.talk_idle_s)),
        ("Wake word chime", on_off(s.wake_chime)),
        ("Crash reports", on_off(s.crash_reports)),
    ]
}

/// The safety fields that differ between `file` and `now`, as a person
/// reads them (one that differs only in a value not shown, such as the
/// cloud speech model while speech runs on this PC, is "Other settings").
pub fn changes(file: &Settings, now: &Settings) -> Vec<Change> {
    let mut out: Vec<Change> = shown(file)
        .into_iter()
        .zip(shown(now))
        .filter(|((_, a), (_, b))| a != b)
        .map(|((name, file), (_, now))| Change { name, file, now })
        .collect();
    if out.is_empty() && !same_protected(&Safety::of(file), &Safety::of(now)) {
        out.push(Change {
            name: "Other settings",
            file: "changed".into(),
            now: "as set in Heffy".into(),
        });
    }
    out
}

/// The notice when the file was changed outside Heffy.
pub fn notice(changed: &[Change]) -> String {
    let names: Vec<&str> = changed.iter().map(|c| c.name).collect();
    format!(
        "Heffy's settings file was changed outside Heffy. Heffy kept the values you set in Heffy for: {}.",
        names.join(", ")
    )
}

/// The question's first line.
pub fn reason(why: &Why) -> String {
    match why {
        Why::Missing => "Heffy has no protected copy of your safety settings: this is the first start of this version, or the copy was removed from Windows Credential Manager.".into(),
        Why::Unreadable(_) => "Heffy could not read its protected copy of your safety settings in Windows Credential Manager (it was changed there, or Windows could not read it).".into(),
    }
}

/// The copy as it goes into Credential Manager.
pub fn sealed_blob(s: &Settings) -> Result<Vec<u8>, String> {
    let blob = crate::protect::protect(Safety::of(s).to_json().as_bytes(), LABEL)?;
    if blob.len() > MAX_BLOB {
        return Err("the settings are too long to keep in Windows Credential Manager".into());
    }
    Ok(blob)
}

/// What a blob read from Credential Manager holds.
pub fn opened(blob: &[u8]) -> Stored {
    match crate::protect::unprotect(blob, LABEL) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(s) => Stored::Found(s),
            Err(_) => Stored::Failed("the stored copy is not text".into()),
        },
        Err(e) => Stored::Failed(e),
    }
}

/// Credential Manager access for the copy.
pub mod vault {
    use super::Stored;

    pub fn read(service: &str) -> Stored {
        match imp::read(&format!("{service}/{}", super::TARGET)) {
            Ok(Some(blob)) => super::opened(&blob),
            Ok(None) => Stored::Missing,
            Err(e) => Stored::Failed(e),
        }
    }

    /// Stores the copy of `s`. No key is deleted (the legacy seal key stays).
    pub fn write(service: &str, s: &crate::contracts::Settings) -> Result<(), String> {
        let blob = super::sealed_blob(s)?;
        imp::write(&format!("{service}/{}", super::TARGET), super::TARGET, &blob)
    }

    pub fn delete(service: &str) -> Result<(), String> {
        imp::delete(&format!("{service}/{}", super::TARGET))
    }

    #[cfg(windows)]
    pub(crate) mod imp {
        use windows::Win32::Foundation::{ERROR_NOT_FOUND, WIN32_ERROR};
        use windows::Win32::Security::Credentials::{
            CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
            CredWriteW,
        };
        use windows::core::{HSTRING, PWSTR};

        fn wide(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }

        /// The blob; None only when there is no such credential.
        pub fn read(target: &str) -> Result<Option<Vec<u8>>, String> {
            let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
            if let Err(e) = unsafe { CredReadW(&HSTRING::from(target), CRED_TYPE_GENERIC, None, &mut cred) } {
                return if WIN32_ERROR::from_error(&e) == Some(ERROR_NOT_FOUND) {
                    Ok(None)
                } else {
                    Err(format!("Windows Credential Manager: {}", e.message()))
                };
            }
            if cred.is_null() {
                return Err("Windows Credential Manager gave nothing".into());
            }
            // SAFETY: CredReadW filled `cred`; it is freed once, below.
            unsafe {
                let c = &*cred;
                let blob = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
                };
                CredFree(cred as *const _);
                Ok(Some(blob))
            }
        }

        pub fn write(target: &str, user: &str, value: &[u8]) -> Result<(), String> {
            let mut target_w = wide(target);
            let mut user_w = wide(user);
            let mut blob = value.to_vec();
            let cred = CREDENTIALW {
                Flags: CRED_FLAGS(0),
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(target_w.as_mut_ptr()),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                UserName: PWSTR(user_w.as_mut_ptr()),
                ..Default::default()
            };
            let result = unsafe { CredWriteW(&cred, 0) };
            result.map_err(|e| {
                format!(
                    "Windows could not keep the settings in Credential Manager: {}",
                    e.message()
                )
            })
        }

        pub fn delete(target: &str) -> Result<(), String> {
            match unsafe { CredDeleteW(&HSTRING::from(target), CRED_TYPE_GENERIC, None) } {
                Ok(()) => Ok(()),
                Err(e) if WIN32_ERROR::from_error(&e) == Some(ERROR_NOT_FOUND) => Ok(()),
                Err(e) => Err(e.message().to_string()),
            }
        }
    }

    #[cfg(not(windows))]
    pub(crate) mod imp {
        pub fn read(_: &str) -> Result<Option<Vec<u8>>, String> {
            Err("Credential Manager is Windows only".into())
        }
        pub fn write(_: &str, _: &str, _: &[u8]) -> Result<(), String> {
            Err("Credential Manager is Windows only".into())
        }
        pub fn delete(_: &str) -> Result<(), String> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mine() -> Settings {
        Settings {
            provider: "openai:gpt-5.5".into(),
            mode: "drive".into(),
            drive_consent: true,
            disclosure_accepted: true,
            memory_enabled: false,
            voice_local: true,
            speech_model: Some("parakeet:v3".into()),
            ..Settings::default()
        }
    }

    fn found(s: &Settings) -> Stored {
        Stored::Found(Safety::of(s).to_json())
    }

    /// 0.2.6: picking Drive is the OK. Only a Drive profile without the
    /// consent flag changes; every other mode and a profile that already has
    /// the consent stay as they are.
    #[test]
    fn drive_means_consent_flips_only_a_drive_profile_without_it() {
        let drive = Settings {
            mode: "drive".into(),
            drive_consent: false,
            start_mode_chosen: false,
            ..Settings::default()
        };
        let n = drive_means_consent(&drive).unwrap();
        assert!(n.mode == "drive" && n.drive_consent && n.start_mode_chosen);
        let padded = Settings {
            mode: " drive ".into(),
            ..drive.clone()
        };
        assert!(drive_means_consent(&padded).unwrap().drive_consent);
        for mode in ["dry-run", "guide", "background"] {
            let s = Settings {
                mode: mode.into(),
                ..drive.clone()
            };
            assert!(drive_means_consent(&s).is_none(), "{mode}");
        }
        assert!(drive_means_consent(&n).is_none(), "consent already given");
    }

    #[test]
    fn a_first_start_always_uses_built_in_defaults() {
        assert_eq!(
            start(&mine(), false, Stored::Missing),
            Start::Use {
                settings: Settings::new_install(),
                write: true,
                notice: None
            }
        );
    }

    /// TASK-VOICE 1: a new install starts with the wake word on, in the
    /// protected copy; an existing install keeps its choice whatever the
    /// update's defaults say.
    #[test]
    fn only_a_new_install_starts_with_the_wake_word_on() {
        let Start::Use {
            settings, write: true, ..
        } = start(&Settings::default(), false, Stored::Missing)
        else {
            panic!()
        };
        assert!(settings.wake_on);
        assert!(
            settings.launch_at_login,
            "the installer's sign-in option is on by default"
        );
        assert_eq!(settings.mode, "drive", "Heffy acts by default; the OK comes with setup");
        assert!(settings.acting_default && !settings.drive_consent);
        assert_eq!(
            Settings {
                wake_on: false,
                launch_at_login: false,
                mode: "dry-run".into(),
                acting_default: false,
                schema_version: 0,
                ..settings.clone()
            },
            Settings::default(),
            "only the new install defaults differ"
        );
        // An install from before (a file, no copy yet, or a copy without
        // the wake word) keeps it off.
        let Start::Use { settings, .. } = start(&Settings::default(), true, Stored::Missing) else {
            panic!()
        };
        assert!(!settings.wake_on);
        let mut old = serde_json::to_value(Safety::of(&mine())).unwrap();
        old.as_object_mut().unwrap().remove("wake_on");
        let Start::Use { settings, .. } = start(&mine(), true, Stored::Found(old.to_string())) else {
            panic!()
        };
        assert!(!settings.wake_on);
        // A copy with it off stays off.
        let off = Settings {
            wake_on: false,
            ..mine()
        };
        assert_eq!(
            start(&off, true, found(&off)),
            Start::Use {
                settings: off.clone(),
                write: false,
                notice: None
            }
        );
        // The default the code builds with is still off: only a new profile gets them on.
        assert!(!Settings::default().wake_on);
        assert!(!Settings::default().launch_at_login);
    }

    /// The custom speech server is where the voice goes: protected, named
    /// in the question, dropped by the safer values.
    #[test]
    fn the_custom_speech_server_is_in_the_protected_copy() {
        let s = Settings {
            stt: "custom-stt:whisper-1".into(),
            stt_base_url: "https://stt.example.com/v1".into(),
            voice_local: false,
            speech_model: None,
            ..mine()
        };
        assert_eq!(
            start(&s, true, found(&s)),
            Start::Use {
                settings: s.clone(),
                write: false,
                notice: None
            }
        );
        let edited = Settings {
            stt_base_url: "https://evil.example.net/v1".into(),
            ..s.clone()
        };
        match start(&edited, true, found(&s)) {
            Start::Use {
                settings,
                write,
                notice,
            } => {
                assert_eq!(settings.stt_base_url, s.stt_base_url);
                assert!(write);
                assert!(notice.unwrap().contains("Speech recognition"));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(restrictive(&s).stt_base_url, "");
        let mut old = serde_json::to_value(Safety::of(&mine())).unwrap();
        old.as_object_mut().unwrap().remove("stt_base_url");
        assert!(matches!(
            start(&mine(), true, Stored::Found(old.to_string())),
            Start::Use { write: false, .. }
        ));
        // GigaAM runs on this PC: the safer values keep it.
        let giga = Settings {
            voice_local: true,
            speech_model: Some("gigaam:v4".into()),
            ..mine()
        };
        assert_eq!(restrictive(&giga).speech_model.as_deref(), Some("gigaam:v4"));
    }

    #[test]
    fn sign_in_requires_a_protected_choice_even_after_an_upgrade() {
        let s = Settings {
            launch_at_login: true,
            ..mine()
        };
        let mut old = serde_json::to_value(Safety::of(&s)).unwrap();
        old.as_object_mut().unwrap().remove("launch_at_login");
        let Start::Use { settings, notice, .. } = start(&s, true, Stored::Found(old.to_string())) else {
            panic!("the older protected copy must still load")
        };
        assert!(!settings.launch_at_login);
        assert_eq!(settings.provider, s.provider);
        assert!(notice.unwrap().contains("sign in"));
        assert!(!restrictive(&s).launch_at_login);
        assert_eq!(
            Safety::of(&s).apply(&Settings::default()).launch_at_login,
            s.launch_at_login
        );
    }

    /// A copy from a newer schema may carry fields this build does not know:
    /// the known protected fields still load (strictly validated), while a
    /// copy of a known schema with an extra field is still not one Heffy wrote.
    #[test]
    fn a_newer_copy_ignores_unknown_fields_but_validates_the_known_ones() {
        let s = mine();
        let mut future = serde_json::to_value(Safety::of(&s)).unwrap();
        future["schema_version"] = serde_json::json!(99);
        future["future_safety_field"] = serde_json::json!({"added_by": "a newer version"});
        let decoded = decode_copy(&future.to_string()).unwrap();
        assert_eq!(decoded.schema_version, 99);
        assert_eq!(decoded.confirm_risky, s.confirm_risky);
        assert_eq!(decoded.mode, s.mode);
        assert_eq!(decoded.provider, s.provider);
        assert_eq!(decoded.wake_word, s.wake_word);
        // Known schema versions stay strict: an extra field is not Heffy's copy.
        let mut known = serde_json::to_value(Safety::of(&s)).unwrap();
        known["future_safety_field"] = serde_json::json!(1);
        assert!(matches!(decode_copy(&known.to_string()), Err(Why::Unreadable(_))));
        // A recognized protected field of the wrong type is still unreadable.
        future["confirm_risky"] = serde_json::json!("yes");
        assert!(matches!(decode_copy(&future.to_string()), Err(Why::Unreadable(_))));
    }

    /// The protected copy names the overlay switch `see_heffy`.
    #[test]
    fn the_protected_copy_names_the_overlay_switch() {
        let s = Settings {
            see_heffy: true,
            ..mine()
        };
        let copy = serde_json::to_value(Safety::of(&s)).unwrap();
        assert_eq!(copy.get("see_heffy"), Some(&serde_json::Value::Bool(true)));
        let Start::Use { settings, notice, .. } = start(&s, true, Stored::Found(copy.to_string())) else {
            panic!("the protected copy must still load")
        };
        assert!(settings.see_heffy);
        assert_eq!(notice, None);
    }

    /// A protected copy an older build wrote (it never had the type
    /// settings) still loads with no question, and the text size and font
    /// come from the file: they are ordinary settings.
    #[test]
    fn a_protected_copy_from_before_the_type_settings_still_loads() {
        let s = Settings {
            text_size: "xlarge".into(),
            font: "lexend".into(),
            ..mine()
        };
        let old = serde_json::to_value(Safety::of(&mine())).unwrap();
        assert!(old.get("text_size").is_none() && old.get("font").is_none());
        let Start::Use { settings, notice, .. } = start(&s, true, Stored::Found(old.to_string())) else {
            panic!("the older protected copy must still load")
        };
        assert_eq!(
            (settings.text_size.as_str(), settings.font.as_str()),
            ("xlarge", "lexend")
        );
        assert_eq!(notice, None);
    }

    #[test]
    fn every_setting_is_protected_or_explicitly_classified() {
        let settings = Settings::default();
        let file = serde_json::to_value(&settings).unwrap();
        let protected = serde_json::to_value(Safety::of(&settings)).unwrap();
        let mut remaining: Vec<_> = file
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| protected.get(*k).is_none())
            .map(String::as_str)
            .collect();
        remaining.sort_unstable();
        // custom_providers: the list a person switches between; where frames
        // go is provider_base_url, which is protected. `companion` only picks
        // which drawing shows; hiding it (`show_buddy`) is protected.
        // `text_size` and `font` only change the type: the pill shows the
        // whole question or hands over to the panel at every one of them.
        // `update_auto` only says when to look for a new version: what gets
        // installed must verify against the key built into this copy, and
        // installs only when the person quits or presses Restart, after UAC.
        // `start_mode_chosen` only says setup's mode question was answered;
        // the mode itself is protected.
        assert_eq!(
            remaining,
            [
                "background_hint_dismissed",
                "companion",
                "custom_providers",
                "follow_cursor",
                "font",
                "onboarded",
                "start_mode_chosen",
                "text_size",
                "ui_language",
                "update_auto",
                "update_daily_check",
                "voice_language",
                "voice_name",
                "voice_rate"
            ]
        );
    }

    /// A custom endpoint's address is in the copy: a file that moves it is
    /// put back at start; the safer values drop it with the cloud planner.
    #[test]
    fn a_custom_address_is_protected() {
        let s = Settings {
            provider: "openai-compatible:m".into(),
            provider_base_url: "https://api.example.com/v1".into(),
            ..mine()
        };
        let edited = Settings {
            provider_base_url: "https://evil.example/v1".into(),
            ..s.clone()
        };
        let Start::Use { settings, notice, .. } = start(&edited, true, Stored::Found(Safety::of(&s).to_json())) else {
            panic!("the copy is readable")
        };
        assert_eq!(settings.provider_base_url, "https://api.example.com/v1");
        assert!(notice.unwrap().contains("Custom model address"));
        let r = restrictive(&s);
        assert_eq!((r.provider.as_str(), r.provider_base_url.as_str()), ("", ""));
        // An older copy (no address in it) reads as none.
        let mut old = serde_json::to_value(Safety::of(&s)).unwrap();
        old.as_object_mut().unwrap().remove("provider_base_url");
        assert_eq!(serde_json::from_value::<Safety>(old).unwrap().provider_base_url, "");
        #[cfg(windows)]
        assert!(
            sealed_blob(&Settings {
                provider_base_url: format!("https://{}.example/v1", "a".repeat(180)),
                ..s
            })
            .is_ok()
        );
    }

    /// S14c, U3-12: the stored copy wins over the file, whatever the file
    /// says (an edit, or an older copy of the file put back).
    #[test]
    fn the_stored_copy_wins_over_an_edited_or_older_file() {
        let s = mine();
        assert_eq!(
            start(&s, true, found(&s)),
            Start::Use {
                settings: s.clone(),
                write: false,
                notice: None
            }
        );
        // Not a safety field: the file's value stays.
        let cosmetic = Settings {
            voice_rate: 1.4,
            follow_cursor: false,
            ..s.clone()
        };
        assert_eq!(
            start(&cosmetic, true, found(&s)),
            Start::Use {
                settings: cosmetic.clone(),
                write: false,
                notice: None
            }
        );
        for edit in [
            |s: &mut Settings| s.confirm_risky = false,
            |s: &mut Settings| s.see_heffy = true,
            |s: &mut Settings| s.decider = "openai:x".into(),
            |s: &mut Settings| s.stt = "evil:stt".into(),
            |s: &mut Settings| s.memory_enabled = true,
            |s: &mut Settings| s.brain_url = "ws://127.0.0.1:9/v1/session".into(),
            |s: &mut Settings| s.private_app = Some("bank".into()),
            |s: &mut Settings| s.voice_engine = "openai".into(),
            |s: &mut Settings| s.show_buddy = false,
            |s: &mut Settings| s.countdown = 3600.0,
            |s: &mut Settings| s.microphone_id = Some("other".into()),
        ] {
            let mut t = s.clone();
            t.voice_rate = 1.5;
            edit(&mut t);
            match start(&t, true, found(&s)) {
                Start::Use {
                    settings,
                    write,
                    notice,
                } => {
                    assert_eq!(
                        Safety::of(&settings),
                        Safety::of(&s),
                        "the person's own values come back"
                    );
                    assert_eq!(settings.voice_rate, 1.5, "the rest stays");
                    assert!(write, "the file is written back");
                    assert!(notice.unwrap().contains("changed outside Heffy"));
                }
                other => panic!("{other:?}"),
            }
        }
        // An older file (Drive on, confirmations off) after the person
        // turned both back in Heffy: the stored copy is the newer one.
        let now = Settings {
            confirm_risky: true,
            drive_consent: false,
            mode: "dry-run".into(),
            ..s.clone()
        };
        let old = Settings {
            confirm_risky: false,
            ..s.clone()
        };
        match start(&old, true, found(&now)) {
            Start::Use { settings, .. } => assert!(settings.confirm_risky && !settings.drive_consent),
            other => panic!("{other:?}"),
        }
    }

    /// U3-2: no copy, or one that does not open: never trust the file
    /// silently; run safer and ask.
    #[test]
    fn without_a_readable_copy_heffy_asks_and_runs_safer() {
        let s = Settings {
            confirm_risky: false,
            ..mine()
        };
        for (stored, why) in [
            (Stored::Missing, Why::Missing),
            (
                Stored::Failed("access denied".into()),
                Why::Unreadable("access denied".into()),
            ),
            (
                Stored::Found("{\"confirm_risky\":false}".into()),
                Why::Unreadable("the stored copy is not one Heffy wrote".into()),
            ),
        ] {
            match start(&s, true, stored) {
                Start::Ask { running, file, why: w } => {
                    assert_eq!(file, s);
                    assert_eq!(w, why);
                    assert!(running.confirm_risky && !running.drive_consent && running.mode == "dry-run");
                    assert!(!running.disclosure_accepted && !running.memory_enabled);
                    assert_eq!(running.provider, "", "a cloud model is dropped");
                    assert!(
                        running.voice_local && running.speech_model.as_deref() == Some("parakeet:v3"),
                        "local speech stays local"
                    );
                    assert_eq!(running.stt, "");
                }
                other => panic!("{other:?}"),
            }
        }
        // A first start (no file, or a file with only defaults) asks nothing.
        assert_eq!(
            start(&Settings::default(), false, Stored::Missing),
            Start::Use {
                settings: Settings::new_install(),
                write: true,
                notice: None
            }
        );
        let first = Settings {
            onboarded: true,
            voice_rate: 1.2,
            ..Settings::default()
        };
        assert_eq!(
            start(&first, true, Stored::Missing),
            Start::Use {
                settings: first.clone(),
                write: true,
                notice: None
            }
        );
        // Unreadable with a file at defaults: still asks (defaults send more
        // than the safer values) and writes nothing.
        assert!(matches!(
            start(&first, true, Stored::Failed("x".into())),
            Start::Ask { .. }
        ));
    }

    /// U3-5: the safer values never send more than the file did.
    #[test]
    fn the_safer_values_send_nothing_new() {
        let d = Settings::default();
        let r = restrictive(&d);
        assert!(!r.memory_enabled, "memory off (the default is on)");
        assert_eq!(r.stt, "", "no cloud speech (the default is OpenAI)");
        assert!(!r.voice_local);
        assert_eq!(r.provider, "", "no cloud planner until picked");
        assert_eq!(r.live_provider, "");
        assert_eq!(r.decider, "local");
        assert_eq!(
            (r.capture_mode.as_str(), r.private_app.as_deref()),
            ("private", None),
            "nothing shared until an app is picked"
        );
        assert!(!r.see_heffy && !r.disclosure_accepted && !r.voice_on && !r.drawing_on);
        assert!(r.show_buddy && r.confirm_risky);
        assert_eq!(r.voice_engine, "system");
        let w = restrictive(&Settings {
            wake_on: true,
            wake_word: "Jarvis".into(),
            wake_sensitivity: "high".into(),
            wake_chime: false,
            ..d.clone()
        });
        assert!(!w.wake_on && w.wake_chime, "the wake word off, its chime on");
        assert_eq!((w.wake_word.as_str(), w.wake_sensitivity.as_str()), ("Heffy", "normal"));
        assert_eq!(r.brain_url, d.brain_url);
        assert!(r.auto_start_brain);
        // A local planner stays; a cloud or subscription one does not.
        assert_eq!(
            restrictive(&Settings {
                provider: "ollama:qwen3".into(),
                ..d.clone()
            })
            .provider,
            "ollama:qwen3"
        );
        for cloud in [
            "codex:gpt-5",
            "chatgpt:x",
            "openai-compatible:http://x",
            "vllm:x",
            "openrouter:a/b",
        ] {
            assert_eq!(
                restrictive(&Settings {
                    provider: cloud.into(),
                    ..d.clone()
                })
                .provider,
                "",
                "{cloud}"
            );
        }
        // Private with an app chosen by the file: no app.
        let p = Settings {
            capture_mode: "private".into(),
            private_app: Some("bank".into()),
            ..d.clone()
        };
        assert_eq!(restrictive(&p).private_app, None);
        // Countdown: 3 to 60 s, never longer than the default when unsure.
        assert_eq!(
            restrictive(&Settings {
                countdown: 3600.0,
                ..d.clone()
            })
            .countdown,
            12.0
        );
        assert_eq!(
            restrictive(&Settings {
                countdown: 4.0,
                ..d.clone()
            })
            .countdown,
            4.0
        );
        assert_eq!(clamp_countdown(f64::NAN), 12.0);
        assert_eq!(clamp_countdown(0.5), 3.0);
        // What is not a safety field stays.
        let s = Settings {
            voice_rate: 1.3,
            onboarded: true,
            ..d
        };
        let r = restrictive(&s);
        assert_eq!((r.voice_rate, r.onboarded), (1.3, true));
    }

    #[test]
    fn the_question_names_each_field_with_both_values() {
        let file = Settings {
            confirm_risky: false,
            memory_enabled: true,
            ..mine()
        };
        let c = changes(&file, &restrictive(&file));
        let ask = c.iter().find(|c| c.name.contains("Ask before risky")).unwrap();
        assert_eq!((ask.file.as_str(), ask.now.as_str()), ("off", "on"));
        assert!(c.iter().any(|c| c.name == "Memory" && c.file == "on" && c.now == "off"));
        assert!(c.iter().any(|c| c.name == "Model" && c.file == "openai:gpt-5.5"));
        assert!(
            !c.iter().any(|c| c.name == "Speech recognition"),
            "local speech is unchanged"
        );
        assert!(notice(&c).contains("Memory"));
    }

    /// S18 after U3-2: the wake word is a safety setting, so it is in the
    /// protected copy: turned on, another name, a higher sensitivity or the
    /// chime off written into the file go back to what was set in Heffy.
    #[test]
    fn the_wake_word_is_in_the_protected_copy() {
        let s = Settings {
            wake_on: true,
            wake_word: "Jarvis".into(),
            wake_sensitivity: "low".into(),
            ..mine()
        };
        assert_eq!(
            start(&s, true, found(&s)),
            Start::Use {
                settings: s.clone(),
                write: false,
                notice: None
            }
        );
        let off = Settings {
            wake_on: false,
            ..mine()
        };
        for (stored, edit) in [
            (&off, (|t: &mut Settings| t.wake_on = true) as fn(&mut Settings)),
            (&s, |t: &mut Settings| t.wake_word = "Friday".into()),
            (&s, |t: &mut Settings| t.wake_sensitivity = "high".into()),
            (&s, |t: &mut Settings| t.wake_chime = false),
        ] {
            let mut t = stored.clone();
            edit(&mut t);
            match start(&t, true, found(stored)) {
                Start::Use {
                    settings,
                    write,
                    notice,
                } => {
                    assert_eq!(
                        Safety::of(&settings),
                        Safety::of(stored),
                        "the values set in Heffy come back"
                    );
                    assert!(write);
                    assert!(notice.unwrap().contains("Wake word"));
                }
                other => panic!("{other:?}"),
            }
        }
        // Without a readable copy the wake word runs off until answered.
        match start(&s, true, Stored::Missing) {
            Start::Ask { running, .. } => {
                assert!(!running.wake_on && running.wake_chime);
                assert_eq!(
                    (running.wake_word.as_str(), running.wake_sensitivity.as_str()),
                    ("Heffy", "normal")
                );
                assert!(
                    changes(&s, &running)
                        .iter()
                        .any(|c| c.name == "Wake word" && c.now == "off")
                );
            }
            other => panic!("{other:?}"),
        }
    }

    /// A copy written before the wake word joined it reads the wake word as
    /// off: the file's wake word, which nothing protected, goes back to off,
    /// the default name and normal, and the rest of the copy still wins.
    #[test]
    fn a_copy_from_before_the_wake_word_turns_it_off() {
        let s = mine();
        let mut old = serde_json::to_value(Safety::of(&s)).unwrap();
        for k in ["wake_on", "wake_word", "wake_sensitivity", "wake_chime"] {
            old.as_object_mut().unwrap().remove(k);
        }
        assert_eq!(
            start(&s, true, Stored::Found(old.to_string())),
            Start::Use {
                settings: s.clone(),
                write: false,
                notice: None
            }
        );
        let on = Settings {
            wake_on: true,
            wake_word: "Jarvis".into(),
            wake_sensitivity: "high".into(),
            wake_chime: false,
            ..s.clone()
        };
        match start(&on, true, Stored::Found(old.to_string())) {
            Start::Use {
                settings,
                write,
                notice,
            } => {
                assert!(!settings.wake_on && settings.wake_chime);
                assert_eq!(
                    (settings.wake_word.as_str(), settings.wake_sensitivity.as_str()),
                    ("Heffy", "normal")
                );
                assert_eq!(
                    (settings.mode.as_str(), settings.drive_consent),
                    ("drive", true),
                    "the rest of the copy stays"
                );
                assert!(write);
                assert!(notice.unwrap().contains("Wake word"));
            }
            other => panic!("{other:?}"),
        }
    }

    /// 026-L8-crash-client: crash reports are opt-in and protected. A file
    /// edited to turn them on (the brain or a web page editing settings.json)
    /// does not win over the stored copy, which says off. The safer values
    /// turn them off too, and an older copy without the field reads off.
    #[test]
    fn crash_reports_are_off_by_default_and_sealed_against_file_edits() {
        let s = mine();
        assert!(!s.crash_reports);
        assert!(!Settings::new_install().crash_reports);
        assert!(
            !restrictive(&Settings {
                crash_reports: true,
                ..s.clone()
            })
            .crash_reports
        );
        // An older copy has no such field: it reads off and beats a file that says on.
        let mut old = serde_json::to_value(Safety::of(&s)).unwrap();
        old.as_object_mut().unwrap().remove("crash_reports");
        assert!(!serde_json::from_value::<Safety>(old.clone()).unwrap().crash_reports);
        let edited = Settings {
            crash_reports: true,
            ..s.clone()
        };
        match start(&edited, true, Stored::Found(old.to_string())) {
            Start::Use {
                settings,
                write,
                notice,
            } => {
                assert!(!settings.crash_reports, "the stored copy keeps it off");
                assert!(
                    !write,
                    "a crash flag in the file alone is discarded and changes nothing"
                );
                assert!(notice.is_none(), "and it triggers no tamper notice: {notice:?}");
            }
            other => panic!("{other:?}"),
        }
        // Once the person turns it on in Heffy, the copy keeps it on and a
        // file that says off or was edited gets the stored value back.
        let on = Settings {
            crash_reports: true,
            ..s.clone()
        };
        match start(&on, true, found(&on)) {
            Start::Use { settings, notice, .. } => {
                assert!(settings.crash_reports, "the stored copy keeps it on");
                assert!(notice.unwrap().contains("Crash reports"));
            }
            other => panic!("{other:?}"),
        }
        match start(&s, true, found(&on)) {
            Start::Use { settings, notice, .. } => {
                assert!(settings.crash_reports);
                assert!(notice.unwrap().contains("Crash reports"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_copy_round_trips_and_a_hand_edit_does_not_open() {
        let s = mine();
        let blob = sealed_blob(&s).unwrap();
        assert!(blob.len() <= MAX_BLOB);
        assert_eq!(opened(&blob), Stored::Found(Safety::of(&s).to_json()));
        // Credential Manager's Edit box stores the typed text as UTF-16.
        let json = Safety::of(&Settings {
            confirm_risky: false,
            ..s.clone()
        })
        .to_json();
        let typed: Vec<u8> = json.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(matches!(opened(&typed), Stored::Failed(_)));
        assert!(matches!(opened(json.as_bytes()), Stored::Failed(_)));
        // The longest values a person can pick still fit.
        let long = Settings {
            provider: format!("openrouter:{}", "m".repeat(120)),
            private_app: Some("a".repeat(260)),
            microphone_id: Some("{0.0.1.00000000}.{12345678-1234-1234-1234-123456789abc}".into()),
            wake_on: true,
            wake_word: "\u{0416}".repeat(20),
            wake_sensitivity: "normal".into(),
            ..s
        };
        assert!(sealed_blob(&long).unwrap().len() <= MAX_BLOB);
    }

    /// Against a throwaway service in Credential Manager (never the app's).
    #[cfg(windows)]
    #[test]
    fn credential_manager_tells_missing_from_unreadable() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let service = format!("dev.heffy.test-safety-{}-{nonce}", std::process::id());
        assert_eq!(vault::read(&service), Stored::Missing);
        vault::imp::write(&format!("{service}/{LEGACY_TARGET}"), LEGACY_TARGET, b"old key").unwrap();
        let s = mine();
        vault::write(&service, &s).unwrap();
        assert_eq!(vault::read(&service), Stored::Found(Safety::of(&s).to_json()));
        assert_eq!(
            vault::imp::read(&format!("{service}/{LEGACY_TARGET}")).unwrap(),
            Some(b"old key".to_vec()),
            "no key is deleted: the legacy seal key stays"
        );
        // Edited by hand to a value someone knows: not a copy.
        let typed: Vec<u8> = "k".repeat(64).encode_utf16().flat_map(u16::to_le_bytes).collect();
        vault::imp::write(&format!("{service}/{TARGET}"), TARGET, &typed).unwrap();
        assert!(matches!(vault::read(&service), Stored::Failed(_)));
        vault::delete(&service).unwrap();
        assert_eq!(vault::read(&service), Stored::Missing);
    }
}
