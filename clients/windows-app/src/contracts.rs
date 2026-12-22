//! The types every part of the app agrees on. Each module owns its own
//! implementation; they only meet through these types, so they can be built
//! and tested apart:
//!
//! - `ui` (tray, panel, settings, onboarding, history, hotkeys) turns what the
//!   user does into [`UiAction`]s and shows [`AppView`] snapshots;
//! - `overlay` draws the companion on every monitor from [`OverlayCmd`]s and
//!   sends the user's answer to a confirmation back as a [`UiAction`];
//! - `audio` captures the microphone as 24 kHz mono PCM16 chunks
//!   ([`MicSource`]) and plays the brain's voice ([`VoiceSink`]);
//! - `keys`, `settings`, `history` keep what persists;
//! - `controller` owns the state machine (the port of macOS `AppState`) and is
//!   the only part that talks to the brain session.
//!
//! Everything here is plain data, OS-neutral and serde-friendly: the panel is a
//! WebView2 page that receives [`AppView`] as JSON and posts [`UiAction`] JSON.

#![allow(dead_code)]

use serde::{Deserialize, Serialize};

pub use heffy_client_core::media::CapturedAudio;

/// Microphone format the brain expects (protocol `x-media` kind 2).
pub const AUDIO_RATE: u32 = 24_000;
/// One chunk is 40 ms: 960 samples, 1920 bytes of little-endian PCM16.
pub const CHUNK_SAMPLES: usize = 960;
pub const CHUNK_BYTES: usize = CHUNK_SAMPLES * 2;

/// What the companion shows. Same eight states and words as macOS
/// (`app/Sources/HeffyClient/UI/Theme.swift`, `BuddyState`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuddyState {
    #[default]
    Idle,
    Listening,
    Thinking,
    Working,
    Waiting,
    Paused,
    Error,
    Done,
}

impl BuddyState {
    /// From a `computer.label.updated` label, as macOS maps it.
    pub fn from_label(label: &str) -> Self {
        match label {
            "Listening" => Self::Listening,
            "Thinking" => Self::Thinking,
            "Working" => Self::Working,
            "Paused" => Self::Paused,
            "Waiting for you" => Self::Waiting,
            _ => Self::Idle,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Idle => "",
            Self::Listening => "Listening",
            Self::Thinking => "Thinking",
            Self::Working => "Working",
            Self::Waiting => "Waiting for you",
            Self::Paused => "Paused",
            Self::Error => "Error",
            Self::Done => "Done",
        }
    }
}

/// A key combination. `vk` is a Windows virtual-key code (VK_SPACE = 0x20).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shortcut {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
    pub vk: u32,
}

impl Shortcut {
    pub const CTRL_SPACE: Shortcut = Shortcut {
        ctrl: true,
        shift: false,
        alt: false,
        win: false,
        vk: 0x20,
    };
    pub const CTRL_SHIFT_SPACE: Shortcut = Shortcut {
        ctrl: true,
        shift: true,
        alt: false,
        win: false,
        vk: 0x20,
    };
    pub const ALT_SHIFT_SPACE: Shortcut = Shortcut {
        ctrl: false,
        shift: true,
        alt: true,
        win: false,
        vk: 0x20,
    };
}

/// Everything the user can set. Stored as JSON at
/// `%APPDATA%\Heffy\settings.json` (owned by `settings.rs`). Field names
/// follow the macOS UserDefaults keys so docs and support answers carry over.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Planner, `vendor:model` (`openrouter:google/gemini-3.1-flash-lite`).
    pub provider: String,
    /// Decision model passed as `--decider`; `local` needs no key.
    pub decider: String,
    pub brain_url: String,
    pub auto_start_brain: bool,
    /// `dry-run`, `background`, `guide` or `drive`.
    pub mode: String,
    /// `full` or `private`.
    pub capture_mode: String,
    /// Executable name of the Private-mode app (`notepad`).
    pub private_app: Option<String>,
    pub drive_consent: bool,
    pub confirm_risky: bool,
    /// Seconds the confirmation pill waits before it denies (12 by default;
    /// a question that carries its whole text gets up to 15).
    pub countdown: f64,
    pub show_buddy: bool,
    /// Which companion the overlay draws (`paper-plane`, ...: the built-in
    /// assets in `companions/`). Hiding it is `show_buddy`, a safety setting;
    /// which one shows is not: every companion shows every state.
    pub companion: String,
    /// Settings > Appearance: the type of the question pill and the panel,
    /// `small`, `default`, `large` or `xlarge`. Not a safety setting, but
    /// the pill shows the whole question or hands over to the panel at
    /// every size. An unknown value (an older or edited file) is `default`.
    #[serde(deserialize_with = "text_size_or_default")]
    pub text_size: String,
    /// Settings > Appearance: `system` (Segoe UI Variable), `atkinson`,
    /// `lexend` or `source-sans` (the open-licence faces in `fonts/`). An
    /// unknown value is `system`.
    #[serde(deserialize_with = "font_or_default")]
    pub font: String,
    /// Settings > System > App language: `auto` (the Windows display language), `en` or `ru`. An
    /// unknown value (a newer build, a hand edit, a wrong type) is `auto`. Not a safety setting.
    #[serde(deserialize_with = "ui_language_or_default")]
    pub ui_language: String,
    pub follow_cursor: bool,
    pub drawing_on: bool,
    /// Let the model see Heffy's own overlay in frames. Off by default: Heffy
    /// hides its windows from capture only while a frame is grabbed for the
    /// model, so ordinary screenshots still show Heffy. Named `see_heffy`
    /// in settings.json.
    #[serde(rename = "see_heffy")]
    pub see_heffy: bool,
    /// `gemini-live:<model>`, `gemini-duplex:<model>` or `openai-realtime:<model>`.
    pub live_provider: String,
    /// Speak replies aloud.
    pub voice_on: bool,
    /// `system` (Windows voices) or `openai`.
    pub voice_engine: String,
    pub voice_name: Option<String>,
    pub voice_rate: f64,
    /// Speech-to-text on this computer instead of a cloud model.
    pub voice_local: bool,
    /// BCP-47 or `auto`.
    pub voice_language: String,
    /// `parakeet:v3`, `whisper:small`, ... when `voice_local`.
    pub speech_model: Option<String>,
    /// Cloud speech-to-text spec when not local (`openai:gpt-4o-mini-transcribe`).
    pub stt: String,
    /// Your own OpenAI-compatible speech server for `custom-stt:<model>`
    /// (https, or http on this PC); empty for every other choice.
    pub stt_base_url: String,
    pub talk_shortcut: Shortcut,
    pub open_shortcut: Shortcut,
    pub microphone_id: Option<String>,
    pub memory_enabled: bool,
    /// Kept for old settings files (an older build's daily check, which
    /// never ran); [`Settings::update_auto`] is the setting now.
    pub update_daily_check: bool,
    /// Settings > About > Updates: once a day Heffy asks GitHub for a signed
    /// newer release, downloads it and installs it when you quit. None: not
    /// decided yet, so the panel shows the first-check notice and nothing is
    /// checked until it has been on screen; Some(false): off.
    pub update_auto: Option<bool>,
    pub disclosure_accepted: bool,
    pub onboarded: bool,
    pub launch_at_login: bool,
    /// The installer run whose sign-in choice was already sealed (the
    /// installer's ChoiceStamp value). A new value is a one-time transfer of
    /// the installer's page answer; changing only the unprotected
    /// StartWithWindows marker later keeps this stamp and changes nothing.
    #[serde(default)]
    pub installer_stamp: Option<String>,
    /// Listen for the assistant's name ("Heffy, open the browser"). Off by
    /// default; the brain's local detector hears the name, nothing leaves the
    /// PC before it.
    pub wake_on: bool,
    /// The name: 3 to 20 Latin or Cyrillic letters, not only everyday words.
    pub wake_word: String,
    /// `low`, `normal` or `high`.
    pub wake_sensitivity: String,
    /// Seconds to keep listening after a phrase (0: one request per name).
    #[serde(default = "talk_idle_default", deserialize_with = "talk_idle_or_default")]
    pub talk_idle_s: u32,
    /// A short soft sound when the name is heard.
    pub wake_chime: bool,
    /// Where an `openai-compatible:` planner is (a custom endpoint the
    /// person added): `--base-url` for the brain. In the protected copy,
    /// since screen frames and the key go there. Empty: the brain's default.
    pub provider_base_url: String,
    /// The custom OpenAI-compatible endpoints the person added, to switch
    /// between them. Only `provider_base_url` decides where frames go.
    pub custom_providers: Vec<CustomProvider>,
    /// The person answered setup's "do things for me, or only show me?":
    /// `mode` is then their choice, and setup shows it selected. False on a
    /// fresh install, so nothing looks chosen that they did not choose.
    pub start_mode_chosen: bool,
    /// The person declined the suggestion to switch to Background.
    pub background_hint_dismissed: bool,
    /// 0.2.5: the acting default (Heffy does the task on the whole screen) was
    /// applied to this profile: a new install starts there, an existing one
    /// is moved once. Sealed with the safety settings, so it is not a file
    /// edit that can bring the migration back.
    pub acting_default: bool,
    /// Send an anonymous crash report after a crash (ADR 0003). Off by
    /// default; the person turns it on in setup or in Settings > Privacy.
    /// Kept in the protected copy (`seal::Safety`), so neither the settings
    /// file nor the brain can turn it on.
    pub crash_reports: bool,
    /// The settings schema version (0.2.6, issue 7): the migration chain in
    /// `settings_migrate` stamps it when it runs. A document without the
    /// field is version 1 (everything before 0.2.6); the in-memory default
    /// is 0, "not stamped yet".
    pub schema_version: u32,
}

#[cfg(test)]
mod contract_tests {
    use super::Settings;

    #[test]
    fn a_new_install_starts_with_crash_reports_off() {
        assert!(!Settings::new_install().crash_reports);
        assert!(!Settings::default().crash_reports);
    }
}

pub const TEXT_SIZE_DEFAULT: &str = "default";
pub const FONT_DEFAULT: &str = "system";
pub const UI_LANGUAGE_DEFAULT: &str = "auto";

/// A known `text_size`, or the default for anything else (a value a newer
/// build or a hand edit wrote, a wrong type): never a reason to set the
/// whole settings file aside.
fn text_size_or_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_str()
        .and_then(crate::overlay::theme::TextSize::parse)
        .map_or(TEXT_SIZE_DEFAULT, |t| t.key())
        .to_string())
}

/// A known `font`, or the system face for anything else.
fn font_or_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_str()
        .and_then(crate::overlay::theme::FontChoice::parse)
        .map_or(FONT_DEFAULT, |f| f.key())
        .to_string())
}

pub const fn talk_idle_default() -> u32 {
    30
}

pub const fn valid_talk_idle(seconds: u32) -> u32 {
    match seconds {
        0 | 10 | 20 | 30 | 60 | 120 => seconds,
        _ => talk_idle_default(),
    }
}

pub fn talk_idle_or_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .map_or(talk_idle_default(), valid_talk_idle))
}

/// A known `ui_language`, or `auto` for anything else (a value a newer
/// build or a hand edit wrote, a wrong type): never a reason to set the
/// whole settings file aside.
fn ui_language_or_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_str()
        .map(crate::ui::lang::known_or_auto)
        .unwrap_or(UI_LANGUAGE_DEFAULT)
        .to_string())
}

/// A custom OpenAI-compatible endpoint (Settings > Models, "Custom").
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomProvider {
    pub name: String,
    pub base_url: String,
    pub model: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: "openrouter:google/gemini-3.1-flash-lite".into(),
            decider: "local".into(),
            brain_url: "ws://127.0.0.1:8765/v1/session".into(),
            auto_start_brain: true,
            mode: "dry-run".into(),
            capture_mode: "full".into(),
            private_app: None,
            drive_consent: false,
            confirm_risky: true,
            countdown: 12.0,
            show_buddy: true,
            companion: crate::companion::DEFAULT_ID.into(),
            text_size: TEXT_SIZE_DEFAULT.into(),
            font: FONT_DEFAULT.into(),
            ui_language: UI_LANGUAGE_DEFAULT.into(),
            follow_cursor: false,
            drawing_on: true,
            see_heffy: false,
            live_provider: "gemini-live:gemini-live-1".into(),
            voice_on: false,
            voice_engine: "system".into(),
            voice_name: None,
            voice_rate: 1.0,
            voice_local: false,
            voice_language: "auto".into(),
            speech_model: None,
            stt: "openai:gpt-4o-mini-transcribe".into(),
            stt_base_url: String::new(),
            talk_shortcut: Shortcut::CTRL_SPACE,
            open_shortcut: Shortcut::ALT_SHIFT_SPACE,
            microphone_id: None,
            memory_enabled: true,
            update_daily_check: false,
            update_auto: None,
            disclosure_accepted: false,
            onboarded: false,
            launch_at_login: false,
            installer_stamp: None,
            wake_on: false,
            wake_word: WAKE_WORD_DEFAULT.into(),
            wake_sensitivity: "normal".into(),
            talk_idle_s: talk_idle_default(),
            wake_chime: true,
            provider_base_url: String::new(),
            custom_providers: Vec::new(),
            start_mode_chosen: false,
            background_hint_dismissed: false,
            acting_default: false,
            crash_reports: false,
            schema_version: 0,
        }
    }
}

impl Settings {
    /// What a brand new install starts with: the defaults, the wake word
    /// on, and "Open Heffy when I sign in" on (the installer's default; the
    /// installer's own choice replaces it when one was stored). Only
    /// `seal::start` uses it, for a profile with no settings file and no
    /// protected copy, so an update never changes the choice of an existing
    /// install. Nothing listens before the onboarding's voice step, where
    /// the person can still uncheck the wake word (the controller's
    /// `wake_armed`).
    pub fn new_install() -> Settings {
        // Heffy acts by default (0.2.5): "drive" on the whole screen. The
        // consent is the one line of setup (`choose_start_mode`), so until
        // the person continues there, nothing acts.
        Settings {
            mode: "drive".into(),
            acting_default: true,
            wake_on: true,
            launch_at_login: true,
            // A profile this build creates is at the current schema.
            schema_version: crate::settings_migrate::CURRENT,
            ..Settings::default()
        }
    }
}

pub const WAKE_WORD_DEFAULT: &str = "Heffy";
/// The speech worker's name for the wake word model (`heffy wake-model`).
pub const WAKE_MODEL: &str = "wake";

/// Everyday words a name may not be made of alone (S24, GLM W3): said all the
/// time, they would wake Heffy all the time. The brain's `wake.COMMON_WORDS`,
/// word for word; tests/test_wake.py keeps the copies equal.
const WAKE_COMMON: &[&str] = &[
    "hey",
    "hello",
    "hiya",
    "yes",
    "yeah",
    "yep",
    "yup",
    "nope",
    "okay",
    "alright",
    "sure",
    "fine",
    "good",
    "great",
    "cool",
    "right",
    "well",
    "stop",
    "wait",
    "cancel",
    "please",
    "thanks",
    "sorry",
    "what",
    "why",
    "who",
    "how",
    "where",
    "when",
    "the",
    "and",
    "you",
    "your",
    "this",
    "that",
    "then",
    "there",
    "here",
    "now",
    "just",
    "like",
    "really",
    "maybe",
    "not",
    "but",
    "for",
    "all",
    "one",
    "two",
    "\u{043D}\u{0435}\u{0442}",
    "\u{0432}\u{043E}\u{0442}",
    "\u{0442}\u{0430}\u{043A}",
    "\u{044D}\u{0442}\u{043E}",
    "\u{043A}\u{0430}\u{043A}",
    "\u{0447}\u{0442}\u{043E}",
    "\u{0433}\u{0434}\u{0435}",
    "\u{043A}\u{0442}\u{043E}",
    "\u{0442}\u{0430}\u{043C}",
    "\u{0442}\u{0443}\u{0442}",
    "\u{0443}\u{0436}\u{0435}",
    "\u{0435}\u{0449}\u{0435}",
    "\u{0435}\u{0449}\u{0451}",
    "\u{043F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}",
    "\u{043F}\u{043E}\u{043A}\u{0430}",
    "\u{043E}\u{043A}\u{0435}\u{0439}",
    "\u{0430}\u{0433}\u{0430}",
    "\u{0443}\u{0433}\u{0443}",
    "\u{0441}\u{0442}\u{043E}\u{043F}",
    "\u{0430}\u{043B}\u{043B}\u{043E}",
    "\u{0441}\u{043B}\u{0443}\u{0448}\u{0430}\u{0439}",
    "\u{0441}\u{043F}\u{0430}\u{0441}\u{0438}\u{0431}\u{043E}",
    "\u{043F}\u{043E}\u{0436}\u{0430}\u{043B}\u{0443}\u{0439}\u{0441}\u{0442}\u{0430}",
    "\u{0434}\u{0430}\u{0432}\u{0430}\u{0439}",
    "\u{043B}\u{0430}\u{0434}\u{043D}\u{043E}",
    "\u{0445}\u{043E}\u{0440}\u{043E}\u{0448}\u{043E}",
    "\u{043F}\u{043E}\u{043D}\u{044F}\u{0442}\u{043D}\u{043E}",
    "\u{043A}\u{043E}\u{0440}\u{043E}\u{0447}\u{0435}",
    "\u{0431}\u{043B}\u{0438}\u{043D}",
    "\u{043C}\u{043D}\u{0435}",
    "\u{043C}\u{0435}\u{043D}\u{044F}",
    "\u{0442}\u{0435}\u{0431}\u{044F}",
    "\u{0435}\u{0433}\u{043E}",
    "\u{043E}\u{043D}\u{0430}",
    "\u{043E}\u{043D}\u{0438}",
    "\u{043D}\u{0430}\u{0434}\u{043E}",
    "\u{043C}\u{043E}\u{0436}\u{043D}\u{043E}",
    "\u{043D}\u{0443}\u{0436}\u{043D}\u{043E}",
    "\u{0441}\u{0435}\u{0439}\u{0447}\u{0430}\u{0441}",
    "\u{043F}\u{043E}\u{0442}\u{043E}\u{043C}",
    "\u{0442}\u{043E}\u{0436}\u{0435}",
    "\u{043F}\u{0440}\u{043E}\u{0441}\u{0442}\u{043E}",
    "\u{043E}\u{0447}\u{0435}\u{043D}\u{044C}",
    "\u{0437}\u{0434}\u{0435}\u{0441}\u{044C}",
    "\u{0438}\u{0437}\u{0432}\u{0438}\u{043D}\u{0438}",
];

/// The name as the brain accepts it (3 to 20 Latin or Cyrillic letters,
/// words split by one space or hyphen, not only everyday words), tidied;
/// `Err` says why not.
pub fn check_wake_word(word: &str) -> Result<String, String> {
    let w = word.split_whitespace().collect::<Vec<_>>().join(" ");
    let letters = w.chars().filter(|c| c.is_alphabetic()).count();
    if !(3..=20).contains(&letters) {
        return Err("The name needs 3 to 20 letters.".into());
    }
    let latin = |c: char| c.is_ascii_alphabetic();
    let cyr = |c: char| matches!(c, '\u{0410}'..='\u{044F}' | '\u{0401}' | '\u{0451}');
    let ok = |is: &dyn Fn(char) -> bool| w.split([' ', '-']).all(|part| !part.is_empty() && part.chars().all(is));
    if !(ok(&latin) || ok(&cyr)) {
        return Err("Use only Latin or only Cyrillic letters, with a space or hyphen between words.".into());
    }
    // S24: "Ъъ" or "Hmm" give the models nothing to listen for (wake.py NO_VOWEL).
    let vowel = |c: char| {
        "AEIOUYaeiouy\u{0410}\u{0415}\u{0401}\u{0418}\u{041E}\u{0423}\u{042B}\u{042D}\u{042E}\u{042F}\u{0430}\u{0435}\u{0451}\u{0438}\u{043E}\u{0443}\u{044B}\u{044D}\u{044E}\u{044F}".contains(c)
    };
    if !w.chars().any(vowel) {
        return Err("The name needs a vowel, or Heffy cannot hear it.".into());
    }
    if w.split([' ', '-'])
        .all(|part| WAKE_COMMON.contains(&part.to_lowercase().as_str()))
    {
        return Err(
            "That word comes up in everyday speech, so Heffy would wake all the time. Pick a name people rarely say."
                .into(),
        );
    }
    Ok(w)
}

/// Wake word listening as the panel shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WakeView {
    /// The brain's detector listens for the name now.
    pub listening: bool,
    /// The name was heard and the request is being said.
    pub heard: bool,
    /// The name need not be said again while the conversation is open.
    pub talk_open: bool,
    pub talk_left_s: u32,
    /// How the detector spells the name ("HEH-fee", "хеффи").
    pub heard_as: Vec<String>,
    /// Why it does not listen.
    pub error: Option<String>,
    /// On in Settings but not listening now: the header's short reason
    /// ("Wake word off: no brain"); None while it listens, while it is off
    /// in Settings, or while the talk key or Live has the microphone.
    pub off: Option<String>,
    /// Paused: Windows is locked, disconnected or on the secure desktop (S21).
    pub paused: bool,
    /// Who gets the audio after the name, in plain words (S22); empty while off.
    pub audio_to: String,
    /// That audio goes over the internet to a speech-to-text service.
    pub cloud: bool,
    /// An installed speech model on this PC to offer instead (its spec).
    pub local_offer: Option<String>,
    /// The detector's model (spec `wake`): installed, download progress.
    pub model: SpeechModelView,
    /// Listening may start: the person finished the onboarding's voice step
    /// (or all of it, or turned the wake word on in Settings). Before that a
    /// new install's wake word is on but nothing listens or downloads.
    pub armed: bool,
}

/// "Test the name" (Settings > Voice) as the page shows it: the brain's
/// detector listens for the name for a few seconds and says whether it heard
/// it. Only the person's own click starts it (`UiAction::WakeTestStart`);
/// `UiAction::WakeTestStop` cancels it. Nothing heard here is transcribed,
/// kept or started.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WakeTestView {
    /// The connected brain is the one Heffy started and it can test the
    /// name (`wake_test` in session.created, S20).
    pub available: bool,
    /// Asked (`wake.test.start`); the brain's answer is awaited and the
    /// microphone is still closed.
    pub starting: bool,
    /// The brain said the test is on: the microphone is open for it, with
    /// the red dot.
    pub on: bool,
    /// The name being tested, as the brain spells it.
    pub word: Option<String>,
    /// Seconds of the test left while it is on.
    pub seconds_left: Option<u32>,
    /// The microphone's level during the test (dBFS, `wake.test.level`).
    pub level_db: Option<f64>,
    /// The detector's level gate is open (it hears speech, not just noise).
    pub gate_open: bool,
    /// The last test's result, from the brain.
    pub result: Option<WakeTestResultView>,
    /// Why the test did not start or ended without a result, one line.
    pub error: Option<String>,
}

/// `wake.test.result` as the brain sent it: `message` is the headline
/// ("Heard you." or "Did not hear the name."), `hint_text` the line under it
/// (absent when heard), `hint` its code (none, quiet, close, close_high,
/// higher, say, no_audio).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WakeTestResultView {
    pub heard: bool,
    pub hint: String,
    pub message: String,
    pub hint_text: Option<String>,
    /// The loudest moment of the test (dBFS).
    pub level_db: f64,
}

/// The last speech-to-text key check (Settings > Voice, onboarding).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SttCheckView {
    /// The spec checked (`groq:whisper-large-v3-turbo`).
    pub spec: String,
    /// The custom server checked, for `custom-stt`.
    pub base_url: String,
    pub running: bool,
    pub ok: bool,
    /// One line for the person: what the service answered.
    pub message: String,
}

/// Provider key env vars the app can store (Credential Manager, `keys.rs`).
pub const KEY_ENVS: &[&str] = &[
    "OPENROUTER_API_KEY",
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "GEMINI_API_KEY",
    "DEEPSEEK_API_KEY",
    // Groq: a model and speech to text.
    "GROQ_API_KEY",
    // Speech to text only.
    "ASSEMBLYAI_API_KEY",
    "DEEPGRAM_API_KEY",
    "CUSTOM_STT_API_KEY",
];

/// A key value typed in Settings: the plain string on the wire, never in a
/// debug print or a log (S7h).
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

impl std::ops::Deref for Secret {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Secret {
    fn from(s: &str) -> Secret {
        Secret(s.to_string())
    }
}

impl From<String> for Secret {
    fn from(s: String) -> Secret {
        Secret(s)
    }
}

/// Something the user did, from the panel (JSON from WebView2), a hotkey, the
/// tray menu or the overlay's confirmation pill. JSON shape:
/// `{"type":"ask","text":"..."}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum UiAction {
    /// Typed request from the panel's ask field.
    Ask {
        text: String,
    },
    /// Hold-to-talk key pressed / released.
    TalkDown,
    TalkUp,
    Live {
        on: bool,
    },
    /// Stop the current task (the panel's Stop, the tray, the stop key, or
    /// the compact overlay status pill's Stop).
    Stop,
    /// Answer to a `confirm.request`. `injected` is true when the click was
    /// synthetic (`SendInput`): the controller ignores those.
    ConfirmReply {
        id: String,
        ok: bool,
        injected: bool,
    },
    /// The panel's card of question `id` became visible: its settle starts
    /// again (U3-10). Can only make an answer wait longer.
    ConfirmShown {
        id: String,
    },
    /// The answer to [`SettingsAsk`]: keep the file's values or the safer
    /// ones. `injected` as for `ConfirmReply`.
    SettingsAnswer {
        keep: bool,
        injected: bool,
    },
    SetMode {
        mode: String,
    },
    /// Setup's answer to "do things for me, or only show me?": `background`
    /// or `dry-run`, saved as the mode the panel starts in. Leaves
    /// `confirm_risky` as it is.
    ChooseStartMode {
        mode: String,
    },
    /// A choice on the panel's suggestion to switch to Background.
    BackgroundHint {
        id: String,
        enable: bool,
        #[serde(default = "synthetic")]
        injected: bool,
    },
    /// "Do it for real" under a Dry-run result: Background, and the same
    /// request again. Only the person's own click on the panel's button
    /// counts: the shell sets `injected` unless the mouse hook saw a real
    /// click there (as for `ConfirmReply`), and a missing flag counts as
    /// synthetic. Nothing else sends it: not the model, not a wake request,
    /// not a timer.
    RunForReal {
        task_id: String,
        #[serde(default = "synthetic")]
        injected: bool,
    },
    /// "Work in <app>" under the line that says the launch step opened it:
    /// pick that app for Background (Share: Private, one app) and save it
    /// with the seal. The same rule as `RunForReal`: only the person's own
    /// click on the panel's button, never the model, a wake request or a
    /// timer; the app is the one the panel shows, never one the page names.
    WorkIn {
        task_id: String,
        #[serde(default = "synthetic")]
        injected: bool,
    },
    SaveSettings {
        settings: Settings,
    },
    SaveKey {
        env: String,
        value: Secret,
    },
    DeleteKey {
        env: String,
    },
    CopyAnswer,
    InsertAnswer,
    DismissAnswer,
    Replay {
        task_id: String,
    },
    RetryBrain,
    RepairHomeAccess {
        #[serde(default = "synthetic")]
        injected: bool,
    },
    InstallSpeechModel {
        spec: String,
    },
    RemoveSpeechModel {
        spec: String,
    },
    /// Stop the running download.
    CancelSpeechModel,
    /// Check that a speech-to-text choice works: its saved key, with one
    /// request that sends no audio.
    CheckStt {
        spec: String,
        base_url: String,
    },
    /// The onboarding's voice step is done with the wake word checked (or
    /// its Retry): listening may start now, the detector is fetched if
    /// missing, and an earlier refusal is tried again.
    WakeSetup,
    /// "Test the name" (Settings > Voice): it opens the microphone, so only
    /// the person's own click on the button counts, in the visible panel or
    /// the Settings window: the shell sets `injected` unless the mouse hook
    /// saw a real click there (as for `ConfirmReply`), and a missing flag
    /// counts as synthetic. Nothing else sends it: not the model, a task, a
    /// request after the name or a timer.
    WakeTestStart {
        #[serde(default = "synthetic")]
        injected: bool,
    },
    /// Cancel the test. Any click (closing the microphone is always allowed);
    /// the shell sends it too when the Settings window closes.
    WakeTestStop,
    AcceptDisclosure,
    FinishOnboarding,
    OpenPanel,
    OpenSettings,
    /// Settings on one tab, and maybe a part of it: `models:GEMINI_API_KEY`
    /// (the panel's Live switch when Live has no key), `general` (the app
    /// Background acts in). The page ignores a tab it does not have.
    OpenSettingsAt {
        tab: String,
    },
    OpenHistory,
    OpenOnboarding,
    /// The model step on its own ("Connect a model" in the panel, or the
    /// model name there): the onboarding window on that step.
    OpenConnect,
    /// Check a provider and list its models (the model step). `key`: one
    /// typed now, saved in Credential Manager only when the check passes;
    /// None uses the saved one. `model` empty: list only. `ping` false:
    /// no request to the model. A passing check with a model switches
    /// Heffy to it.
    ConnectCheck {
        vendor: String,
        #[serde(default)]
        model: String,
        #[serde(default)]
        key: Option<Secret>,
        /// The custom endpoint (`openai-compatible` only).
        #[serde(default)]
        base_url: String,
        /// Its name, kept with it in Settings.
        #[serde(default)]
        name: String,
        #[serde(default = "yes")]
        ping: bool,
    },
    /// Which agent CLIs are signed in (the ChatGPT plan through Codex).
    ConnectAccounts,
    /// Ollama and LM Studio on this PC and their models.
    ConnectLocal,
    /// `codex login` in a window of its own, then the sign-in state.
    ConnectLogin,
    /// Use the signed-in ChatGPT plan (`chatgpt:` and its model).
    UseSubscription {
        #[serde(default)]
        model: String,
    },
    /// Forget a custom endpoint and its key.
    RemoveCustom {
        base_url: String,
    },
    /// "Keep it on this PC": what it would download (for the panel's size line).
    OnThisPcPlan,
    /// Download the vision and speech models (or continue a stopped
    /// download), test them, and switch Heffy to them.
    KeepOnThisPc,
    /// Pause the download; the next KeepOnThisPc continues it.
    CancelOnThisPc,
    /// Delete the vision model and its runner (not while Heffy uses them).
    RemoveOnThisPc,
    /// "Check for updates" (Settings > About, the tray menu): ask GitHub now,
    /// and download a verified newer release. It reaches the network and can
    /// stage an update that a later Quit installs, so only the person's own
    /// click counts: the shell sets `injected` unless the mouse hook (or a
    /// real key on the tray menu) saw it, and a missing flag counts as
    /// synthetic (G2-2).
    CheckUpdates {
        #[serde(default = "synthetic")]
        injected: bool,
    },
    /// "Restart" on a downloaded update: install it now and open Heffy again.
    /// It starts an installer, so only the person's own click counts: the
    /// shell sets `injected` unless the mouse hook saw a real click on the
    /// button, and a missing flag counts as synthetic (R1-6).
    RestartToUpdate {
        #[serde(default = "synthetic")]
        injected: bool,
    },
    /// The panel showed the first-check notice (sent by the shell while the
    /// panel is visible): automatic updates start unless turned off.
    UpdateNoticeShown,
    /// The notice's buttons: keep automatic updates, or turn them off. That
    /// opts into (or out of) network checks, so only the person's own click
    /// counts: the shell sets `injected` unless the mouse hook saw a real click
    /// on the button, and a missing flag counts as synthetic (G8).
    UpdateNotice {
        keep: bool,
        #[serde(default = "synthetic")]
        injected: bool,
    },
    /// "The update was not installed" card: the person dismissed the shared
    /// refusal sentence and action. Changes only what the page shows.
    DismissUpdateRefusal,
    /// "Repair installation": verify the kept download again with the same
    /// signature, SHA-256 and size checks and install it if it still passes,
    /// otherwise check for the update again. It can start an installer, so
    /// only the person's own click counts, as for CheckUpdates.
    RepairInstallation {
        #[serde(default = "synthetic")]
        injected: bool,
    },
    /// The panel lost focus / Esc in the panel.
    HidePanel,
    /// Quit Heffy. With a downloaded update this also installs it, so that
    /// part needs the person's own click: the shell sets `injected` unless
    /// the mouse hook saw a real click on Quit, and a missing flag counts as
    /// synthetic. A synthetic Quit still quits, and installs nothing (R1-6).
    Quit {
        #[serde(default = "synthetic")]
        injected: bool,
    },
    /// "Export diagnostics" (Settings > About): a zip of redacted facts,
    /// settings, doctor lines and logs, saved where the person chooses. It
    /// reads no key, reaches no network and sends nothing anywhere, so it
    /// runs on the person's click alone (the page itself refuses a synthetic
    /// click, like every other action of its kind).
    ExportDiagnostics {},
}

fn yes() -> bool {
    true
}

/// "Keep it on this PC" as the panel shows it (`controller/offline.rs`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OnThisPcView {
    /// `checking`, `unavailable`, `missing` (nothing or part downloaded),
    /// `downloading`, `testing`, `ready` (downloaded and tested), `removing`.
    pub state: String,
    /// `Qwen3-VL 2B`.
    pub vision_name: String,
    /// The speech model it brings (`gigaam:v4`) and its name.
    pub speech: String,
    pub speech_name: String,
    /// Megabytes still to download, and in all.
    pub need_mb: f64,
    pub total_mb: f64,
    /// Megabytes downloaded in this run's progress.
    pub done_mb: f64,
    /// `vision`, `speech` or `test` while installing.
    pub step: String,
    /// Why the last download or test failed, or why it cannot run here.
    pub error: Option<String>,
    /// The setup test: how long pointing took, and on what.
    pub test_ms: Option<f64>,
    /// `gpu` or `cpu`.
    pub device: String,
    /// Before the download: `fast` (a graphics card the runner would use,
    /// seconds a step), `slow` (about a minute a step on the processor) or
    /// empty (not known yet).
    pub speed: String,
    /// That card's name, if there is one.
    pub card: String,
    /// Heffy's planner is the model on this PC now.
    pub active: bool,
}

/// One model in a provider's list (`heffy connect check`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelEntry {
    pub id: String,
    pub name: String,
    /// Takes images; None when the provider's list does not say.
    pub vision: Option<bool>,
    /// USD per million tokens, when the provider's list gives it.
    pub price_in: Option<f64>,
    pub price_out: Option<f64>,
    pub context: u64,
    /// In `tested_models.json`: passed Heffy's benchmark.
    pub tested: bool,
    /// Heffy's suggested model for this provider (picked at once in the app).
    pub recommended: bool,
}

/// The result of one check (`ConnectCheck`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckView {
    /// `openai`, `ollama`, or `custom:<base url>`.
    pub target: String,
    pub model: String,
    pub ok: bool,
    /// key, credit, model, network, not-running, url, rate, region, timeout, other.
    pub problem: Option<String>,
    /// For people: what is wrong and what to do.
    pub message: String,
    /// The model was checked with a request (not only listed).
    pub pinged: bool,
}

/// A local model server (Ollama, LM Studio) as `heffy connect local` found it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalServer {
    pub running: bool,
    pub models: Vec<ModelEntry>,
    pub message: Option<String>,
}

/// The model step: what is being checked, what was found.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectView {
    /// What is being checked now: a target, `accounts`, `local` or `login`.
    pub busy: Vec<String>,
    /// The last check of each target.
    pub checks: std::collections::BTreeMap<String, CheckView>,
    /// Each target's model list from its last check.
    pub models: std::collections::BTreeMap<String, Vec<ModelEntry>>,
    /// Ready models per provider for the app's Model dropdowns (from the
    /// brain's `providers.MODEL_CHOICES`; the ChatGPT plan is read live from
    /// Codex). Separate from `models`, which are the lists a key check read.
    pub provider_models: std::collections::BTreeMap<String, Vec<ModelEntry>>,
    /// codex, claude, antigravity: signed-in, signed-out, missing, ... (`accounts.py`).
    pub accounts: std::collections::BTreeMap<String, String>,
    /// ollama, lmstudio.
    pub local: std::collections::BTreeMap<String, LocalServer>,
    /// The planner in Settings passed a check in this run (or is the
    /// ChatGPT plan, signed in): the model step may end.
    pub verified: Option<String>,
    /// No model can run: no key, no sign-in, nothing picked, or the server
    /// on this PC is not running. The panel offers "Connect a model".
    pub needed: Option<String>,
    /// Custom endpoints (their base URLs) with a key saved.
    pub custom_keys: Vec<String>,
    /// The helper could not run at all (a broken install).
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrainState {
    #[default]
    Starting,
    Ready,
    /// A listener the app did not start holds the port.
    Foreign,
    Failed,
    HomeAccessDenied,
    Stopped,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrainView {
    pub state: BrainState,
    /// One line for the user when not ready: what is wrong and what to do.
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskView {
    pub id: String,
    pub title: String,
    pub status: String,
    /// Last step shown under the title ("Click Save").
    pub step: Option<String>,
    pub started_at: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HistoryItem {
    pub id: String,
    pub title: String,
    pub status: String,
    pub mode: String,
    pub started_at: f64,
    pub seconds: f64,
    pub steps: Vec<String>,
    pub answer: Option<String>,
    /// "wake": heard after the wake word, not typed or said with the talk
    /// key (S17). Absent from items saved before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// Ran on this PC with no AI model: "command" (an instant command),
    /// "routine" (a saved routine) or "answer" (Heffy's own answer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
    /// How it was done, in words: "Done by a built-in command, no model
    /// used" or "Planned by Claude Haiku 5.5" (`book::how_done`). Absent from
    /// items saved before and from tasks an older brain ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KeyStatus {
    pub env: String,
    pub set: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeechModelView {
    pub spec: String,
    /// `Parakeet v3`.
    pub name: String,
    /// One line on what it is good at.
    pub note: String,
    pub installed: bool,
    pub size_mb: Option<f64>,
    /// 0..1 while downloading.
    pub progress: Option<f64>,
    /// Being removed.
    pub removing: bool,
    /// Not known yet (the first status check runs).
    pub checking: bool,
    /// Why the last download or removal failed.
    pub error: Option<String>,
    /// The languages it hears, in words ("Russian and English").
    pub languages: String,
    /// How quickly it turns 5 s of speech into text on a usual PC.
    pub speed: String,
    /// Language codes it is the best choice for (`ru`).
    pub best_for: Vec<String>,
}

/// A confirmation the brain is waiting for (`confirm.request`), shown in the
/// panel as well as on the overlay's pill. Only a real click answers it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ConfirmView {
    pub id: String,
    pub summary: String,
    /// Whole seconds until it denies by itself.
    pub seconds_left: f64,
    /// B2: a spoken yes or no answers this question too (not risky ones,
    /// and only while the client listens for it).
    #[serde(default)]
    pub voice: bool,
    /// The whole text the summary clipped (`confirm.request.detail`, N4),
    /// every hidden character escaped (`safety::detail_text`); the panel's
    /// card shows it in a scrolling box under the question. None when the
    /// summary shows everything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// The most of an answer the app keeps, shows, speaks, types or saves:
/// megabytes of model text would freeze the panel (S15).
pub const MAX_ANSWER_CHARS: usize = 4000;

/// `text` cut to [`MAX_ANSWER_CHARS`], saying how much was left out.
pub fn clamp_answer(text: &str) -> String {
    let n = text.chars().count();
    if n <= MAX_ANSWER_CHARS {
        return text.to_string();
    }
    let keep = MAX_ANSWER_CHARS - 40;
    let head: String = text.chars().take(keep).collect();
    format!("{head} \u{2026} [{} characters not shown]", n - keep)
}

/// A structured live failure the panel shows as one notice and one button.
/// The controller classifies the brain's error once, in Rust, so the page
/// never matches raw text to decide what a Live failure means.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveNotice {
    /// The plain sentence the panel shows and the pill says.
    pub text: String,
    /// The action id for the notice's button; empty when there is no button.
    pub action: String,
    /// The button's words; empty when there is no button.
    pub label: String,
}

/// Classify a Live error into the sentence and button the panel shows.
/// Every string is a Live error here: an unrecognized one gets the generic
/// Live sentence rather than its raw internal text.
pub fn live_notice(raw: &str) -> LiveNotice {
    let t = raw.trim();
    if t == "live session closed" {
        return LiveNotice {
            text: "Live stopped because the connection to the brain closed.".into(),
            ..LiveNotice::default()
        };
    }
    let Some(rest) = t.strip_prefix("Live could not start:") else {
        return LiveNotice {
            text: "Live could not start. Check the Live model and its key in Settings.".into(),
            action: "settings:models".into(),
            label: "Open model settings".into(),
        };
    };
    let rest = rest.trim_start();
    let lower = rest.to_lowercase();
    if lower.contains("no gemini api key") || lower.contains("needs a gemini key") {
        return LiveNotice {
            text: "Live talk needs a Gemini key.".into(),
            action: "settings:models:GEMINI_API_KEY".into(),
            label: "Add Gemini key".into(),
        };
    }
    if lower.contains("no openai api key") {
        return LiveNotice {
            text: "Live talk needs an OpenAI key.".into(),
            action: "settings:models:OPENAI_API_KEY".into(),
            label: "Add OpenAI key".into(),
        };
    }
    if [
        "python-socks",
        "invalidproxy",
        "importerror",
        "connecterror",
        "connectionerror",
        "timeouterror",
        "proxy",
    ]
    .iter()
    .any(|w| lower.contains(w))
    {
        return LiveNotice {
            text: "Live could not start because its connection did not work. Check the network or the Live key in Settings."
                .into(),
            action: "settings:models".into(),
            label: "Open model settings".into(),
        };
    }
    if lower.contains("not allowed") {
        return LiveNotice {
            text: "Live is not allowed with this brain's settings.".into(),
            action: "settings:models:brain".into(),
            label: "Open model settings".into(),
        };
    }
    LiveNotice {
        text: "Live could not start. Check the Live model and its key in Settings.".into(),
        action: "settings:models".into(),
        label: "Open model settings".into(),
    }
}

/// 026-B1-messages: the companion's pill shows an error too. It shows the
/// same sentence the panel's notice table (`NOTICE_TABLE` in ui/app.js)
/// shows, matched by prefix — never a traceback, an exception name or an
/// internal word. An error the table does not know becomes one generic
/// sentence (the panel shows the same sentence with "Open settings").
pub fn person_text(raw: &str) -> String {
    let t = raw.trim();
    if t.starts_with("Task failed: ") || t.starts_with("Model call failed (") {
        return if t.starts_with("Model call failed (") {
            "The model could not answer, so the task stopped.".into()
        } else {
            "The task failed before it finished.".into()
        };
    }
    if t.starts_with("Task exceeded its time limit") {
        return "The task took too long and stopped.".into();
    }
    if t.starts_with("Stopped after ") {
        return "Heffy stopped after many steps without finishing.".into();
    }
    if t.contains("the same actions kept repeating") {
        return "Heffy stopped because the same steps kept repeating.".into();
    }
    if t.starts_with("Task ended without verification") {
        return "Heffy could not confirm the task finished, so it stopped.".into();
    }
    if t.starts_with("Stop the task first: ") {
        return "Stop the running task first, then try again.".into();
    }
    if t.starts_with("Heffy is not taking screenshots: ") {
        return "Heffy stopped clicking and typing because it cannot see the screen safely.".into();
    }
    if let Some(rest) = t.strip_prefix("Heffy has no ").filter(|r| r.contains(" key yet.")) {
        let name = rest.split(" key yet.").next().unwrap_or("").trim();
        if !name.is_empty() && !name.contains('\n') {
            let article = if ['A', 'E', 'I', 'O', 'U'].contains(&name.chars().next().unwrap_or(' ')) {
                "an"
            } else {
                "a"
            };
            return format!("Heffy needs {article} {name} key to use this model.");
        }
    }
    if t.starts_with("Live could not start:") || t == "live session closed" {
        return live_notice(t).text;
    }
    if t == "Invalid event or busy session" {
        return "Something went wrong.".into();
    }
    if t == "Microphone stopped: no sound" {
        return "Your microphone stopped, so Heffy cannot hear you.".into();
    }
    if t.starts_with("Microphone unavailable") || t.starts_with("Could not start the microphone") {
        return "Heffy could not open your microphone.".into();
    }
    if t.starts_with("Voice stays on this computer: Live is off") {
        return "Live is off while your voice stays on this PC.".into();
    }
    // The controller's own short pill lines (not notices from the brain) are
    // already plain words for the person; they pass through as they are.
    for plain in [
        "Stopped: \u{201c}stop\u{201d} was heard after the name",
        "Heffy could not hear you.",
        "Heffy is still finishing that request.",
        "Hold the talk keys while you speak.",
        "Speech recognized. Task did not start.",
        "No speech model yet",
        "No brain to talk to",
        "No sound from the microphone",
        "Microphone stopped: Live is off",
        "Heffy runs on this PC: Live is off",
        "Port taken by another program",
        "Heffy stopped",
        "Heffy is not running",
        "Key not accepted",
        "No model connected",
        "Lost the connection",
        "Blocked for safety",
    ] {
        if t.starts_with(plain) {
            return t.to_string();
        }
    }
    // Anything else the table does not know is never shown raw (internal
    // words, exception names, stack-like text): the same generic sentence
    // the panel shows, with its "Open settings" button.
    "Heffy ran into an unexpected problem.".into()
}

/// The start-up question about the safety settings (U3-2): why, and each
/// field with its value in the file and the safer value used until then.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsAsk {
    pub reason: String,
    /// `[name, in the file, used now]`.
    pub changes: Vec<(String, String, String)>,
}

fn synthetic() -> bool {
    true
}

/// A task that ended in Dry-run: what the panel and the bubble say, and the
/// task "Do it for real" runs again.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DryRunDone {
    pub task_id: String,
    /// The request, as History shows it.
    pub title: String,
    /// "I only showed what I would do. Nothing was clicked."
    pub line: String,
    /// Background acts on one app on Windows (Private mode with an app):
    /// none is picked, so "Do it for real" cannot run it yet and says so.
    /// False for an `open`, which the launch step opens with no app picked.
    pub needs_app: bool,
    /// The request was an `open` (an instant command): "Do it for real"
    /// opens it for real even with no app picked.
    pub opens: bool,
}

/// The launch step opened something for real ("Do it for me" with no app
/// picked): what the panel says, and the app "Work in" picks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenedDone {
    pub task_id: String,
    /// What came up: the app's name ("Microsoft Edge"), the folder or the link.
    pub name: String,
    /// "Opened Microsoft Edge. To let me work inside it, press Work in Microsoft Edge."
    pub line: String,
    /// The button's words ("Work in Microsoft Edge"), when the app's window
    /// came up and Private mode can pick it; None for a folder or a link.
    pub button: Option<String>,
}

/// Why Heffy cannot think now, in plain words, and the one thing that fixes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CantThink {
    /// What the pill and the header say ("Another program is using my port").
    pub short: String,
    /// The card's second line: the cause and what to do.
    pub line: String,
    /// The button that fixes it: `connect` (Connect a model), `retry`
    /// (start Heffy again) or `brain` (Settings > Models).
    pub fix: String,
    /// True when the person's typed request was kept and will be sent as
    /// soon as Heffy can think again.
    #[serde(default)]
    pub saved: bool,
}

/// One snapshot of everything the panel shows. Sent to WebView2 as JSON
/// (`{"type":"view", ...}`) whenever it changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AppView {
    pub brain: BrainView,
    /// The connected brain was not started by Heffy, so nothing proves
    /// whose it is; the panel says so (S7b).
    #[serde(default)]
    pub brain_unverified: bool,
    /// Why Heffy cannot think now, from what the app knows (a program on
    /// its port, no key, a key the provider refused, a brain that stopped):
    /// the panel's "I can't think" card and the pill say it. None while a
    /// brain is connected or on its way.
    #[serde(default)]
    pub cant_think: Option<CantThink>,
    /// The last task ended in Dry-run: the line and the "Do it for real"
    /// button. None once anything else starts or the mode changes.
    #[serde(default)]
    pub dry_run: Option<DryRunDone>,
    /// The last task opened something for real in the launch step: the line
    /// and the "Work in" button. None once anything else starts.
    #[serde(default)]
    pub opened: Option<OpenedDone>,
    pub buddy: BuddyState,
    /// Brain label as sent (`Thinking`), for the status line.
    pub label: String,
    pub listening: bool,
    /// 0..1 microphone level while listening.
    pub mic_level: f32,
    pub live_on: bool,
    pub mode: String,
    pub task: Option<TaskView>,
    /// The confirmation the brain waits for, if any.
    pub confirm: Option<ConfirmView>,
    /// The confirmation or preview that can offer a switch to Background.
    #[serde(default)]
    pub background_hint: Option<String>,
    /// Heffy could not read its protected copy of the safety settings and
    /// asks whether to keep the file's values (U3-2).
    #[serde(default)]
    pub settings_ask: Option<SettingsAsk>,
    /// Last `say` text, shown in the answer card.
    pub answer: Option<String>,
    /// Heffy wrote `answer` itself, with no AI model: a local command's
    /// answer ("what can I say") or a typed routine command.
    #[serde(default)]
    pub answer_local: bool,
    /// What the user said, as transcribed.
    pub transcript: Option<String>,
    pub recent: Vec<HistoryItem>,
    pub keys: Vec<KeyStatus>,
    pub speech_models: Vec<SpeechModelView>,
    pub wake: WakeView,
    /// "Test the name" (Settings > Voice).
    #[serde(default)]
    pub wake_test: WakeTestView,
    /// Why no speech model can run on this PC (the brain has no local speech).
    pub speech_problem: Option<String>,
    /// The last speech-to-text key check.
    #[serde(default)]
    pub stt_check: Option<SttCheckView>,
    /// The brain will turn speech into text with the DeepSeek model's own key
    /// (`brainhost::speech_by_model`): the voice step needs no other key.
    #[serde(default)]
    pub speech_by_model: bool,
    pub microphones: Vec<(String, String)>,
    /// The model step (onboarding, Settings > Models, the panel's button).
    #[serde(default)]
    pub connect: ConnectView,
    /// "Keep it on this PC".
    #[serde(default)]
    pub on_this_pc: OnThisPcView,
    pub settings: Settings,
    /// Short notices (shortcut taken, update ready, mic blocked).
    pub notices: Vec<String>,
    /// A Live failure classified in Rust (sentence and button), so the panel
    /// does not classify raw Live text with regular expressions.
    #[serde(default)]
    pub live_notice: Option<LiveNotice>,
    /// Built-in updates.
    #[serde(default)]
    pub update: UpdateView,
    /// "Export diagnostics" (Settings > About).
    #[serde(default)]
    pub diag: DiagView,
    pub version: String,
}

/// "Export diagnostics" (Settings > About) as the page shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiagView {
    /// `idle`, `choosing` (the Save-as dialog is open), `exporting`,
    /// `saved`, `cancelled` or `error`.
    pub phase: String,
    /// Where the zip was saved, when it was.
    pub path: String,
    /// Why the export could not finish, when it could not.
    pub error: String,
}

/// Built-in updates as the panel, Settings and the tray show them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateView {
    /// `idle`, `checking`, `downloading`, `verifying` (a kept download is
    /// checked again at start), `ready` or `installing`.
    pub phase: String,
    /// The newer version being downloaded or ready.
    pub version: String,
    /// Its installer's size in bytes.
    pub size: u64,
    /// 0..1 while downloading.
    pub progress: Option<f64>,
    /// What the last check found, for the person ("Heffy is up to date.").
    pub message: String,
    /// The last check or download failed.
    pub error: bool,
    /// When the last check finished (Unix seconds), 0 for never.
    pub last_check: f64,
    pub notes_url: String,
    pub releases_url: String,
    /// The first-check notice shows in the panel.
    pub notice: bool,
    /// This copy was installed by the Heffy installer (Program Files), so it
    /// can install an update. A developer build only says one exists.
    pub can_install: bool,
    /// Heffy runs as administrator: updates are off until it runs normally.
    #[serde(default)]
    pub admin: bool,
    /// The person declined Windows' prompt for this version: it installs on
    /// Restart only, never again by itself at quit.
    #[serde(default)]
    pub declined: bool,
    /// The single next action: `retry`, `check_again` or `open_releases`.
    #[serde(default)]
    pub action: String,
    /// The waiter refused the last update (`old_version_blocks_upgrade` or
    /// `uac_declined`); empty otherwise. The panel and Settings show its
    /// sentence and one action until the person dismisses it.
    #[serde(default)]
    pub refusal_code: String,
    /// The one plain sentence for `refusal_code`.
    #[serde(default)]
    pub refusal_sentence: String,
    /// The one action for `refusal_code`, shown on the action button.
    #[serde(default)]
    pub refusal_action: String,
    /// The last update result in one plain sentence (its install outcome,
    /// latest download/check failure, or the kept install outcome beside a
    /// startup verification); empty when nothing was recorded yet.
    #[serde(default)]
    pub last_result: String,
    /// The last update result is a success rather than a failure.
    #[serde(default)]
    pub last_result_ok: bool,
    /// The last attempt failed and this copy can install: show Repair installation.
    #[serde(default)]
    pub repair: bool,
    /// A newer version the last check found that this copy does not download
    /// (a developer build only says one exists); empty when there is none.
    #[serde(default)]
    pub available: String,
}

/// What the overlay draws. The overlay owns one click-through, top-most,
/// capture-excluded window per monitor. Coordinates are virtual-screen
/// physical pixels (the same space as the brain's displays).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OverlayCmd {
    /// Status pill near the buddy cursor, and the compact top status pill
    /// (Listening, Working, Waiting, Paused) with its Stop button. `text`
    /// overrides the state word.
    State {
        state: BuddyState,
        text: Option<String>,
    },
    MicLevel {
        level: f32,
    },
    /// Reply bubble (`say`), fades after a few seconds.
    Say {
        text: String,
    },
    /// Live transcript bubble.
    Transcript {
        text: String,
    },
    /// Fly the buddy cursor to a point (the agent is about to act there).
    Point {
        x: f64,
        y: f64,
    },
    /// Fly to the foreground window. Opening a window gets a ripple.
    Act {
        ripple: bool,
    },
    /// Return to the corner or the user's pointer.
    Rest {
        follow: bool,
    },
    /// `ink.draw` event, as received.
    Ink {
        event: serde_json::Value,
    },
    /// An `x-draw` line (box, arrow, label, answer...), as received.
    Draw {
        command: serde_json::Value,
    },
    Clear,
    /// Show the confirmation pill; the user's answer comes back as
    /// `UiAction::ConfirmReply`. Denies by itself when `seconds` run out.
    /// `more`: the question has more text than its summary
    /// (`confirm.request.detail`), which only the panel shows: the pill then
    /// offers the panel, never Yes.
    Confirm {
        id: String,
        summary: String,
        seconds: f64,
        more: bool,
    },
    /// The brain withdrew or answered the request; hide the pill.
    ConfirmDone {
        id: String,
    },
    /// Let the model see the overlay in frames (`see_heffy`).
    VisibleToCapture {
        visible: bool,
    },
    Show {
        visible: bool,
    },
    /// Wake word listening is on: a small mark by the companion while idle.
    Wake {
        on: bool,
    },
    /// The conversation stays open between requests.
    Talk {
        open: bool,
    },
    /// Draw this companion (an id from `companion::all()`; an unknown one
    /// draws the default).
    Companion {
        id: String,
    },
    /// Settings > Appearance changed (or at start): the question pill's
    /// text size and font (`Settings::text_size`, `Settings::font`; an
    /// unknown value draws the default).
    Appearance {
        text_size: String,
        font: String,
    },
}

/// The microphone. Implemented with WASAPI in `audio/`.
pub trait MicSource: Send {
    /// Starts capture from `device` (an endpoint id, `None` = default). Calls
    /// `on_chunk` with exactly [`CHUNK_BYTES`] of 24 kHz mono PCM16 every 40 ms
    /// plus the capture times of its first and last sample, and `on_level`
    /// with 0..1 about 20 times a second, from an audio thread.
    fn start(
        &mut self,
        device: Option<&str>,
        on_chunk: Box<dyn FnMut(CapturedAudio) + Send>,
        on_level: Box<dyn FnMut(f32) + Send>,
    ) -> Result<(), String>;
    /// Stops capture; the last partial chunk is delivered (zero-padded is not
    /// allowed: a short final chunk is fine) before this returns.
    fn stop(&mut self) -> Result<(), String>;
}

/// The brain's voice (protocol kind 3, 24 kHz mono PCM16).
pub trait VoiceSink: Send {
    fn play(&mut self, pcm: &[u8]);
    /// Drop everything queued (barge-in, Esc).
    fn flush(&mut self);
    /// Something queued is still playing (GLM W4: the wake word stays muted
    /// for the end of a Live reply too).
    fn is_playing(&self) -> bool {
        false
    }
}

/// Wakes the UI thread from any thread; the controller then drains its
/// channels on the UI thread. Implemented by `ui` (a posted window message).
pub trait Waker: Send + Sync {
    fn wake(&self);
}

#[cfg(test)]
mod notice_text_tests {
    use super::person_text;

    /// 026-B1-messages: the pill says what the panel's notice table says,
    /// never a traceback or an exception name.
    #[test]
    fn the_pill_says_what_the_panel_says() {
        assert_eq!(
            person_text("Task failed: ValueError: boom at line 3"),
            "The task failed before it finished."
        );
        assert_eq!(
            person_text("Model call failed (gpt-4o-mini): HTTP 503"),
            "The model could not answer, so the task stopped."
        );
        assert_eq!(
            person_text("Task exceeded its time limit"),
            "The task took too long and stopped."
        );
        assert_eq!(
            person_text("Stopped after 12 turns without finishing"),
            "Heffy stopped after many steps without finishing."
        );
        assert_eq!(
            person_text("Stopped: the same actions kept repeating without progress"),
            "Heffy stopped because the same steps kept repeating."
        );
        assert_eq!(
            person_text("Task ended without verification: no check ran"),
            "Heffy could not confirm the task finished, so it stopped."
        );
        assert_eq!(
            person_text("Stop the task first: Heffy does not change the app while the agent acts"),
            "Stop the running task first, then try again."
        );
        assert_eq!(
            person_text(
                "Heffy is not taking screenshots: the desktop is switched to another user. Until it can see the screen safely it refuses every click"
            ),
            "Heffy stopped clicking and typing because it cannot see the screen safely."
        );
        assert_eq!(
            person_text("Heffy has no Anthropic key yet. Add it in Settings > Models."),
            "Heffy needs an Anthropic key to use this model."
        );
        assert_eq!(
            person_text("Heffy has no OpenAI key yet. Add it in Settings > Models."),
            "Heffy needs an OpenAI key to use this model."
        );
        assert_eq!(
            person_text("Live could not start: httpx.ConnectError: refused by the proxy"),
            "Live could not start because its connection did not work. Check the network or the Live key in Settings."
        );
        assert_eq!(
            person_text(
                "Live could not start: live provider 'openai-realtime:gpt-realtime' is not allowed while Heffy runs its model on this PC"
            ),
            "Live is not allowed with this brain's settings."
        );
        assert_eq!(
            person_text("Live could not start: ProviderError: no Gemini API key (set GEMINI_API_KEY)"),
            "Live talk needs a Gemini key."
        );
        assert_eq!(person_text("Invalid event or busy session"), "Something went wrong.");
        assert_eq!(
            person_text("Microphone stopped: no sound"),
            "Your microphone stopped, so Heffy cannot hear you."
        );
        assert_eq!(
            person_text("Microphone unavailable"),
            "Heffy could not open your microphone."
        );
        assert_eq!(
            person_text("Voice stays on this computer: Live is off"),
            "Live is off while your voice stays on this PC."
        );
        // What is already a sentence for the person passes through as it came.
        for plain in [
            "Stopped: \u{201c}stop\u{201d} was heard after the name. This computer was playing sound at the time, so it may have come from a video or a call. That is 3 spoken stops in the last 10 minutes.",
            "Heffy could not hear you.",
            "Heffy is still finishing that request.",
            "Hold the talk keys while you speak.",
            "Speech recognized. Task did not start.",
            "No speech model yet",
            "Port taken by another program",
            "Lost the connection: ask again",
        ] {
            assert_eq!(person_text(plain), plain, "{plain}");
        }
        // Anything the table does not know is one generic sentence, never raw
        // internal text (the panel shows the same sentence with Open settings).
        for raw in [
            "ValueError: boom at line 3",
            "Traceback (most recent call last): File x.py",
            "Heffy has no key to check this model.",
            "internal state: not set up",
        ] {
            assert_eq!(person_text(raw), "Heffy ran into an unexpected problem.", "{raw}");
        }
    }

    /// 026-B1-3: Live failures become structured notices in Rust, with the
    /// same sentence the pill shows, and no raw internal text reaches the panel.
    #[test]
    fn live_notices_are_structured_and_match_the_pill() {
        use super::{LiveNotice, live_notice};

        let cases: &[(&str, &str, &str, &str)] = &[
            (
                "Live could not start: ProviderError: no Gemini API key (set GEMINI_API_KEY)",
                "Live talk needs a Gemini key.",
                "settings:models:GEMINI_API_KEY",
                "Add Gemini key",
            ),
            (
                "Live could not start: ProviderError: needs a gemini key",
                "Live talk needs a Gemini key.",
                "settings:models:GEMINI_API_KEY",
                "Add Gemini key",
            ),
            (
                "Live could not start: ProviderError: no OpenAI API key",
                "Live talk needs an OpenAI key.",
                "settings:models:OPENAI_API_KEY",
                "Add OpenAI key",
            ),
            (
                "Live could not start: httpx.ConnectError: connection refused by the proxy",
                "Live could not start because its connection did not work. Check the network or the Live key in Settings.",
                "settings:models",
                "Open model settings",
            ),
            (
                "Live could not start: InvalidProxy: bad address",
                "Live could not start because its connection did not work. Check the network or the Live key in Settings.",
                "settings:models",
                "Open model settings",
            ),
            (
                "Live could not start: python-socks is not installed",
                "Live could not start because its connection did not work. Check the network or the Live key in Settings.",
                "settings:models",
                "Open model settings",
            ),
            (
                "Live could not start: TimeoutError: timed out",
                "Live could not start because its connection did not work. Check the network or the Live key in Settings.",
                "settings:models",
                "Open model settings",
            ),
            (
                "Live could not start: live provider 'openai-realtime:gpt-realtime' is not allowed while Heffy runs its model on this PC",
                "Live is not allowed with this brain's settings.",
                "settings:models:brain",
                "Open model settings",
            ),
            (
                "Live could not start: TypeError: cannot read properties of undefined",
                "Live could not start. Check the Live model and its key in Settings.",
                "settings:models",
                "Open model settings",
            ),
            (
                "Live could not start: something unexpected happened",
                "Live could not start. Check the Live model and its key in Settings.",
                "settings:models",
                "Open model settings",
            ),
        ];
        for (raw, text, action, label) in cases {
            assert_eq!(
                live_notice(raw),
                LiveNotice {
                    text: (*text).into(),
                    action: (*action).into(),
                    label: (*label).into(),
                },
                "{raw}"
            );
            assert_eq!(person_text(raw), *text, "{raw}");
        }
        assert_eq!(
            live_notice("something unexpected happened"),
            LiveNotice {
                text: "Live could not start. Check the Live model and its key in Settings.".into(),
                action: "settings:models".into(),
                label: "Open model settings".into(),
            }
        );
        assert_eq!(
            live_notice("live session closed"),
            LiveNotice {
                text: "Live stopped because the connection to the brain closed.".into(),
                ..LiveNotice::default()
            }
        );
        assert_eq!(
            person_text("live session closed"),
            "Live stopped because the connection to the brain closed."
        );
    }
}

#[cfg(test)]
mod secret_tests {
    use super::*;

    /// S7h: a key typed in Settings never shows in a debug print or a log.
    #[test]
    fn a_saved_key_never_prints() {
        let a = UiAction::SaveKey {
            env: "OPENAI_API_KEY".into(),
            value: "sk-abc123secret".into(),
        };
        let d = format!("{a:?}");
        assert!(!d.contains("sk-abc123secret") && d.contains("OPENAI_API_KEY"), "{d}");
        let json = serde_json::to_string(&a).unwrap();
        assert_eq!(
            json,
            r#"{"type":"save_key","env":"OPENAI_API_KEY","value":"sk-abc123secret"}"#
        );
        assert_eq!(serde_json::from_str::<UiAction>(&json).unwrap(), a);
    }

    /// The model step's messages, as `ui/app.js` sends them.
    #[test]
    fn the_model_step_messages_parse() {
        let parse = |s: &str| serde_json::from_str::<UiAction>(s).unwrap();
        let a =
            parse(r#"{"type":"connect_check","vendor":"openai","model":"gpt-6-luna","key":"sk-typed123","ping":true}"#);
        assert!(!format!("{a:?}").contains("sk-typed123"), "a typed key never prints");
        match a {
            UiAction::ConnectCheck {
                vendor,
                model,
                key,
                base_url,
                name,
                ping,
            } => {
                assert_eq!(
                    (vendor.as_str(), model.as_str(), base_url.as_str(), name.as_str(), ping),
                    ("openai", "gpt-6-luna", "", "", true)
                );
                assert_eq!(key.map(|k| k.0), Some("sk-typed123".to_string()));
            }
            other => panic!("{other:?}"),
        }
        // Listing with the saved key: no key, no request to a model.
        let a = parse(r#"{"type":"connect_check","vendor":"openrouter","model":"","key":null,"ping":false}"#);
        assert!(
            matches!(
                a,
                UiAction::ConnectCheck {
                    key: None,
                    ping: false,
                    ..
                }
            ),
            "{a:?}"
        );
        // A pick from the list: ping is on unless the page says otherwise.
        let a = parse(r#"{"type":"connect_check","vendor":"lmstudio","model":"qwen2.5-vl-7b-instruct"}"#);
        assert!(
            matches!(
                a,
                UiAction::ConnectCheck {
                    key: None,
                    ping: true,
                    ..
                }
            ),
            "{a:?}"
        );
        let a = parse(
            r#"{"type":"connect_check","vendor":"openai-compatible","base_url":"https://llm.example.com/v1","name":"Work","model":"m","key":null,"ping":true}"#,
        );
        assert!(
            matches!(a, UiAction::ConnectCheck { ref base_url, ref name, .. } if base_url == "https://llm.example.com/v1" && name == "Work"),
            "{a:?}"
        );
        assert_eq!(
            parse(r#"{"type":"use_subscription","model":""}"#),
            UiAction::UseSubscription { model: String::new() }
        );
        assert_eq!(
            parse(r#"{"type":"remove_custom","base_url":"https://x.example/v1"}"#),
            UiAction::RemoveCustom {
                base_url: "https://x.example/v1".into()
            }
        );
        assert_eq!(parse(r#"{"type":"open_connect"}"#), UiAction::OpenConnect);
        assert_eq!(parse(r#"{"type":"connect_login"}"#), UiAction::ConnectLogin);
        assert_eq!(parse(r#"{"type":"connect_local"}"#), UiAction::ConnectLocal);
        assert_eq!(parse(r#"{"type":"connect_accounts"}"#), UiAction::ConnectAccounts);
    }

    /// The model dropdown: each provider's ready models carry a name and the
    /// recommended mark, and a check result without the mark still parses.
    #[test]
    fn the_ready_model_lists_parse() {
        let m: ModelEntry =
            serde_json::from_str(r#"{"id":"gpt-6-luna","name":"GPT-6 Luna","vision":true,"recommended":true}"#)
                .unwrap();
        assert!(m.recommended && m.vision == Some(true) && m.name == "GPT-6 Luna");
        let plain: ModelEntry = serde_json::from_str(r#"{"id":"a/b"}"#).unwrap();
        assert!(!plain.recommended && plain.vision.is_none());
        let view: ConnectView =
            serde_json::from_str(r#"{"provider_models":{"openai":[{"id":"gpt-6-luna","recommended":true}]}}"#).unwrap();
        assert!(view.provider_models["openai"][0].recommended);
    }
}

/* 026-update-glow start */
#[cfg(test)]
mod update_glow_tests {
    use super::UpdateView;

    /// An update view from before `available` existed still parses, with no
    /// newer version found.
    #[test]
    fn an_old_update_view_without_available_still_parses() {
        let old: UpdateView =
            serde_json::from_str(r#"{"phase":"ready","version":"0.2.7","can_install":true}"#).unwrap();
        assert_eq!(old.available, "");
        assert_eq!(old.version, "0.2.7");
        let new: UpdateView = serde_json::from_str(r#"{"phase":"idle","available":"0.2.7"}"#).unwrap();
        assert_eq!(new.available, "0.2.7");
    }
}
/* 026-update-glow end */
