//! The seams of the controller: everything it starts, plays, stores or
//! talks to goes through these, so the state machine runs in unit tests with
//! fakes and in `--headless-test` without windows.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use heffy_client_core::driver::{Inbound, OwnerSource};
use heffy_client_core::privacy::TargetBinding;
use heffy_client_core::protocol::Point;
use heffy_client_core::session::{ClientConfig, SessionEvent};

use heffy_client_core::session::{LedgerHook, LineHook};

pub use super::connect::{ConnectMsg, ConnectPort, ConnectReq};
pub use super::speech::{SpeechMsg, SpeechPort, SpeechReq};
use crate::contracts::{BrainView, CapturedAudio, KeyStatus, MicSource, OverlayCmd, Settings};

/// Wakes the UI thread (the core driver's waker type).
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Messages from worker threads to the UI thread.
#[derive(Debug)]
pub enum Internal {
    /// From the brain worker: progress (`done` None) or the result of one
    /// `BrainReq::Ensure` with generation `generation`.
    Brain {
        generation: u64,
        view: BrainView,
        done: Option<BrainDone>,
    },
    /// The brain this app started has exited; one line saying why.
    BrainExited(String),
    HomeAccessRepaired {
        generation: u64,
        result: Result<(), String>,
    },
    /// `BrainReq::Stop` is done: the brain is gone and its files are free.
    BrainStopped,
    /// From the microphone's capture thread.
    Mic { generation: u64, msg: MicMsg },
    /// From the session thread: a draw line of session `serial`, checked
    /// and in screen pixels, for the overlay.
    Overlay { serial: u64, cmd: OverlayCmd },
    /// From the speech model worker.
    Speech(SpeechMsg),
    /// From the model step's worker (`heffy connect`).
    Connect(ConnectMsg),
    /// From the update worker (`heffy update`).
    Update(crate::update::UpdateMsg),
    /// From "Export diagnostics" (Settings > About): the save dialog and the
    /// brain's export finished (or were cancelled, or failed).
    Diag(crate::diag_export::DiagDone),
}

#[derive(Debug)]
pub struct BrainDone {
    /// The brain answering is the one this app started (send owner proofs).
    pub owned: bool,
    /// Private mode: the bound app instance and its display, or why not.
    pub target: Result<Option<Target>, String>,
    /// Where the brain this app started listens this run, when it does: the
    /// session connects there, not to `brain_url` (another port when a
    /// program that is not our brain held that one).
    pub url: Option<String>,
    /// Why it runs on another port than the one in Settings, if it does.
    pub moved: Option<String>,
    /// The program that holds the port, when no brain could start for it.
    pub held_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub binding: TargetBinding,
    pub display: u32,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MicMsg {
    Level(f32),
    Opened { muted: bool },
    Stalled,
    Recovered,
    Failed(String),
}

/// Asks of the brain worker (it owns `BrainHost`). Its `Debug` names the
/// keys, never their values (S7h).
#[derive(Clone)]
pub enum BrainReq {
    /// Start or keep the brain for these settings and keys; also resolve
    /// the Private-mode app `private` (on the worker: it may enumerate
    /// windows and open a capture device).
    Ensure {
        generation: u64,
        settings: Box<Settings>,
        keys: Vec<(String, String)>,
        private: Option<String>,
    },
    /// Report `Internal::BrainExited` if ours died.
    Check,
    RepairHomeAccess {
        generation: u64,
    },
    Stop,
}

impl std::fmt::Debug for BrainReq {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BrainReq::Ensure {
                generation,
                settings,
                keys,
                private,
            } => f
                .debug_struct("Ensure")
                .field("generation", generation)
                .field("settings", settings)
                .field("keys", &keys.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>())
                .field("private", private)
                .finish(),
            BrainReq::Check => f.write_str("Check"),
            BrainReq::RepairHomeAccess { generation } => f.debug_tuple("RepairHomeAccess").field(generation).finish(),
            BrainReq::Stop => f.write_str("Stop"),
        }
    }
}

pub trait BrainPort {
    fn send(&mut self, req: BrainReq);
    /// Fresh owner proofs for every connection to the brain this app
    /// started. None: never send proofs (tests, `--no-brain`).
    fn owner(&self) -> Option<OwnerSource>;
}

/// What a new session needs.
pub struct SessionPlan {
    pub cfg: ClientConfig,
    pub url: String,
    pub background: bool,
    pub target: Option<TargetBinding>,
    /// Draw lines (when the session advertises `draw`).
    pub line_hook: Option<LineHook>,
    /// The exactly-once ledger of task actions (issue #11).
    pub ledger_hook: Option<LedgerHook>,
}

/// One running session (the core driver, or a test channel pair).
pub trait SessionPort {
    fn sender(&self) -> Sender<Inbound>;
    fn drain(&mut self) -> Vec<SessionEvent>;
    /// Ends it without blocking the UI thread.
    fn close(self: Box<Self>);
}

/// Puts text on the clipboard.
pub type Clipboard = Box<dyn FnMut(&str) -> Result<(), String>>;

pub type SessionFactory = Box<dyn FnMut(SessionPlan, Option<OwnerSource>) -> Result<Box<dyn SessionPort>, String>>;

/// Spoken replies (`say`) and the Live model's voice.
pub trait Speech {
    fn speak(&mut self, text: &str);
    /// Silence both at once (talk key, Esc, barge-in).
    fn stop(&mut self);
    fn configure(&mut self, s: &Settings);
    /// A reply is being played now (wake word listening pauses meanwhile).
    fn speaking(&self) -> bool {
        false
    }
    /// The short soft sound when the wake word is heard. Returns how long it
    /// sounds (zero when nothing played).
    fn chime(&mut self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
    /// The timeline of sounds Heffy itself plays (issue #12): the sound
    /// report asks it, so its own sounds are not counted as other sound on
    /// this computer.
    fn own_spans(&self) -> std::sync::Arc<crate::audio::OwnSpans> {
        crate::audio::own_spans::global()
    }
}

/// "Export diagnostics" (Settings > About, issue #6). The port asks where
/// to save and runs the brain's one-shot export on its own thread, so the
/// UI never waits on the dialog or the subprocess; it reports through
/// `Internal::Diag`. Tests (and headless runs) answer without a dialog.
pub trait DiagPort {
    /// Ask where to save, then export there with these non-secret app
    /// facts. Reports once through `Internal::Diag` (`DiagDone`). Ignored
    /// while one is already running: the port counts its own work.
    fn export(&self, facts: serde_json::Value);
}

/// A port that reports the export finishing at once (headless runs, which
/// have no person at the desktop to answer a Save-as dialog): it never
/// leaves the About row stuck in "exporting".
pub fn no_diag(internal: Sender<Internal>, wake: Wake) -> Box<dyn DiagPort> {
    Box::new(NoDiag { internal, wake })
}

struct NoDiag {
    internal: Sender<Internal>,
    wake: Wake,
}

impl DiagPort for NoDiag {
    fn export(&self, _facts: serde_json::Value) {
        let _ = self.internal.send(Internal::Diag(crate::diag_export::DiagDone {
            path: None,
            error: Some(
                "Export diagnostics needs the Heffy desktop window; a headless run has no Save-as window.".into(),
            ),
        }));
        (self.wake)();
    }
}

pub trait KeyPort {
    fn set(&mut self, env: &str, value: &str) -> Result<(), String>;
    fn delete(&mut self, env: &str) -> Result<(), String>;
    fn status(&self) -> Vec<KeyStatus>;
    /// The keys handed to the brain for `s`.
    fn brain_keys(&self, s: &Settings) -> Vec<(String, String)>;
    /// One saved key, for a check of that provider ([`ConnectReq`]).
    fn get(&self, env: &str) -> Option<String>;
    /// The stored copy of the safety settings (U3-2, [`crate::seal`]).
    fn safety_read(&self) -> crate::seal::Stored;
    /// Stores the copy of `s`'s safety settings.
    fn safety_write(&mut self, s: &Settings) -> Result<(), String>;
}

impl KeyPort for crate::keys::KeyStore {
    fn set(&mut self, env: &str, value: &str) -> Result<(), String> {
        crate::keys::KeyStore::set(self, env, value)
    }
    fn delete(&mut self, env: &str) -> Result<(), String> {
        crate::keys::KeyStore::delete(self, env)
    }
    fn status(&self) -> Vec<KeyStatus> {
        crate::keys::KeyStore::status(self)
    }
    fn brain_keys(&self, s: &Settings) -> Vec<(String, String)> {
        crate::brainhost::brain_keys(s, self)
    }
    fn get(&self, env: &str) -> Option<String> {
        crate::keys::KeyStore::get(self, env)
    }
    fn safety_read(&self) -> crate::seal::Stored {
        crate::seal::vault::read(self.service())
    }
    fn safety_write(&mut self, s: &Settings) -> Result<(), String> {
        crate::seal::vault::write(self.service(), s)
    }
}

/// Where microphone chunks go: the session once it is connected, else a
/// buffer flushed on connect. `generation` drops late chunks of an earlier capture.
#[derive(Default)]
pub struct Route {
    pub generation: u64,
    pub tx: Option<Sender<Inbound>>,
    pub buffer: Vec<CapturedAudio>,
    /// Wake word listening while a reply plays: chunks are dropped here, so
    /// Heffy does not hear its own voice say its name.
    pub muted: bool,
}

pub type SharedRoute = Arc<Mutex<Route>>;

/// About 60 s of 40 ms chunks waiting for the brain.
pub const MAX_BUFFERED_CHUNKS: usize = 1500;

pub fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Everything the controller drives.
pub struct Ports {
    pub brain: Box<dyn BrainPort>,
    pub sessions: SessionFactory,
    pub mic: Box<dyn MicSource>,
    pub speech: Box<dyn Speech>,
    /// Is this computer playing sound (S17): read while the wake stream is open.
    pub sound: Box<dyn super::wakesound::SoundMeter>,
    /// Windows locked, disconnected or on the secure desktop (S21).
    pub desk: Box<dyn DeskPort>,
    pub keys: Box<dyn KeyPort>,
    /// The pointer in virtual-screen pixels.
    pub cursor: Box<dyn Fn() -> Option<Point>>,
    pub clipboard: Clipboard,
    pub microphones: Box<dyn Fn() -> Vec<(String, String)>>,
    /// The brain's `speech-model` command.
    pub speech_models: Box<dyn SpeechPort>,
    /// The brain's `connect` command (the model step).
    pub connect: Box<dyn ConnectPort>,
    /// The brain's `update` command (built-in updates).
    pub updates: Box<dyn crate::update::UpdatePort>,
    /// "Export diagnostics" (Settings > About): the Save-as dialog and the
    /// brain's one-shot export, off the UI thread ([`DiagPort`]).
    pub diag: Box<dyn DiagPort>,
    /// settings.json (`%APPDATA%\Heffy`).
    pub data_dir: PathBuf,
    /// history.json, memory.json (`%LOCALAPPDATA%\Heffy`, S10).
    pub local_dir: PathBuf,
}

/// Is the person away from this desktop (S21): the session locked or
/// disconnected, or the input desktop not theirs (the lock screen, the
/// secure desktop). The wake word does not listen then.
pub trait DeskPort {
    fn away(&mut self) -> bool;
}

/// Never away (headless runs, which have no person at the desktop).
pub struct NeverAway;
impl DeskPort for NeverAway {
    fn away(&mut self) -> bool {
        false
    }
}

/// Command-line overrides (never saved).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// `--brain URL`.
    pub brain_url: Option<String>,
    /// `--no-brain`: use a brain that already listens; no owner proof.
    pub no_brain: bool,
    /// `--fake`: fake backends, nothing captured or touched.
    pub fake: bool,
    /// Keep a trace of session events (headless test).
    pub trace: bool,
    /// The real shell opens, hides and copies by itself and forwards those
    /// actions only to inform the controller.
    pub shell_pages: bool,
}

#[cfg(test)]
mod debug_tests {
    use super::*;

    /// S7h: the brain's keys never show in a debug print.
    #[test]
    fn brain_keys_never_print() {
        let r = BrainReq::Ensure {
            generation: 3,
            settings: Box::default(),
            keys: vec![("OPENROUTER_API_KEY".into(), "sk-or-v1-topsecret".into())],
            private: None,
        };
        let d = format!("{r:?}");
        assert!(
            !d.contains("topsecret") && d.contains("OPENROUTER_API_KEY") && d.contains('3'),
            "{d}"
        );
    }
}
