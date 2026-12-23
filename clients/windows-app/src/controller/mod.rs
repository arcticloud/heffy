//! The app's state machine, the port of macOS `AppState`. Work package F.
//!
//! Threads and channels:
//!
//! - UI thread (`Shell::run`'s tick): owns [`state::Controller`]. Drains
//!   `UiAction`s (panel, hotkeys, tray, overlay pill, second launch),
//!   [`ports::Internal`] (brain worker, mic levels and events) and the
//!   session's `SessionEvent`s; applies [`state::Effect`]s to the shell and
//!   the overlay. Every producer calls the shell's waker.
//! - brain worker ([`brain`]): owns `BrainHost`; ensure/restart/stop, the
//!   Private-mode target; reports `BrainView`s.
//! - session thread (core driver, [`session`]): backends and the input
//!   monitor are created there; reconnects with backoff by itself.
//! - audio threads: mic chunks go straight to the session's sender (or a
//!   buffer until it connects), levels and events to the UI thread.
//! - instance thread ([`platform::listen`]): a second launch opens the panel.

#![allow(dead_code)]

pub mod applog;
pub mod book;
pub mod brain;
pub mod clipboard;
pub mod connect;
pub mod drawing;
pub mod headless;
pub mod ledger;
pub mod offline;
pub mod platform;
pub mod ports;
pub mod routines;
pub mod session;
pub mod speech;
pub mod state;
#[cfg(test)]
mod tests;
pub mod wakesound;

#[cfg(windows)]
use std::sync::mpsc::channel;
use std::sync::mpsc::{Receiver, Sender};
#[cfg(windows)]
use std::sync::{Arc, Mutex};

#[cfg(windows)]
use applog::log;
use ports::*;
#[cfg(windows)]
use state::{Controller, Effect};

use crate::contracts::{MicSource, Settings};

pub const USAGE: &str = "usage: heffy [--fake]\n       heffy [--brain ws://127.0.0.1:PORT/v1/session] [--no-brain] [--fake]   (debug builds)\n       heffy --self-test [--out FILE] [--timeout SECS]\n       heffy --headless-test --script FILE [--out FILE] [--brain URL] [--no-brain] [--fake]   (debug builds)";

/// `--brain`, `--no-brain`, `--fake` (and the headless flags, returned apart).
pub fn parse_options(args: &[String]) -> Result<(Options, Vec<(String, String)>), String> {
    parse_options_in(args, cfg!(debug_assertions))
}

/// U3-13: `--brain` and `--no-brain` replace the brain the settings name
/// and its owner proof, from a shortcut or the sign-in entry that anything
/// running as the person can edit: debug builds only.
fn parse_options_in(args: &[String], debug: bool) -> Result<(Options, Vec<(String, String)>), String> {
    if !debug && let Some(a) = args.iter().find(|a| matches!(a.as_str(), "--brain" | "--no-brain")) {
        return Err(format!(
            "{a} is in debug builds only; set the brain in Settings\n{USAGE}"
        ));
    }
    let mut o = Options::default();
    let mut extra = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{a} needs a value\n{USAGE}"));
        match a.as_str() {
            "--brain" => o.brain_url = Some(value()?),
            "--no-brain" => o.no_brain = true,
            "--fake" => o.fake = true,
            "--headless-test" | "--self-test" => {}
            "--script" | "--out" | "--timeout" => extra.push((a.clone(), value()?)),
            "--help" | "-h" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    if let Some(url) = &o.brain_url {
        heffy_client_core::transport::loopback_addr(url)?;
    }
    Ok((o, extra))
}

/// Spoken replies with a Windows voice; the Live model's voice is flushed
/// together with it.
#[cfg(windows)]
struct WinSpeech {
    speaker: Option<crate::audio::Speaker>,
    tried: bool,
    voice_name: Option<String>,
    rate: f64,
    voice: session::SharedVoice,
}

#[cfg(windows)]
impl Speech for WinSpeech {
    fn speak(&mut self, text: &str) {
        if self.speaker.is_none() && !self.tried {
            self.tried = true;
            match crate::audio::Speaker::new(self.voice_name.as_deref(), self.rate) {
                Ok(s) => self.speaker = Some(s),
                Err(e) => log(&format!("speech: {e}")),
            }
        }
        if let Some(s) = &self.speaker {
            s.speak(text);
        }
    }
    fn stop(&mut self) {
        if let Some(s) = &self.speaker {
            s.stop();
        }
        if let Some(v) = lock(&self.voice).as_mut() {
            v.flush();
        }
    }
    fn speaking(&self) -> bool {
        // S21: a line queued or rendering counts, not only one playing; so
        // does the end of a Live reply still playing (GLM W4).
        self.speaker.as_ref().is_some_and(|s| s.is_busy()) || session::voice_playing(&self.voice)
    }
    fn chime(&mut self) -> std::time::Duration {
        if self.speaker.is_none() && !self.tried {
            self.tried = true;
            match crate::audio::Speaker::new(self.voice_name.as_deref(), self.rate) {
                Ok(s) => self.speaker = Some(s),
                Err(e) => log(&format!("speech: {e}")),
            }
        }
        match &self.speaker {
            Some(s) => s.chime(),
            None => std::time::Duration::ZERO,
        }
    }
    fn configure(&mut self, s: &Settings) {
        // `openai` voices are not in this build yet: the Windows voice speaks.
        self.voice_name = s.voice_name.clone();
        self.rate = s.voice_rate;
        if let Some(sp) = &self.speaker {
            sp.configure(s.voice_name.as_deref(), s.voice_rate);
        }
    }
}

/// No sound (headless tests).
pub struct Silent;
impl Speech for Silent {
    fn speak(&mut self, _: &str) {}
    fn stop(&mut self) {}
    fn configure(&mut self, _: &Settings) {}
}

/// Where a controller keeps its data: the person's profile for the app, a
/// throwaway folder and in-memory keys for the self-test (U3-1).
pub struct Store {
    pub keys: Box<dyn KeyPort>,
    pub data_dir: std::path::PathBuf,
    pub local_dir: std::path::PathBuf,
    /// brain.log of the brain this controller starts.
    pub brain_log: std::path::PathBuf,
}

impl Store {
    /// Credential Manager, `%APPDATA%\Heffy`, `%LOCALAPPDATA%\Heffy`.
    pub fn profile() -> Store {
        Store {
            keys: Box::new(crate::keys::KeyStore::new()),
            data_dir: crate::settings::data_dir(),
            local_dir: crate::settings::local_dir(),
            brain_log: crate::brainhost::default_log_path(),
        }
    }
}

/// The real ports; `mic` and `speech` are passed in (headless uses fakes).
#[allow(clippy::too_many_arguments)]
pub fn real_ports(
    opts: &Options,
    internal: Sender<Internal>,
    wake: Wake,
    mic: Box<dyn MicSource>,
    speech: Box<dyn Speech>,
    voice: session::SharedVoice,
    sound: Box<dyn wakesound::SoundMeter>,
    desk: Box<dyn DeskPort>,
) -> Result<Ports, String> {
    ports_in(Store::profile(), opts, internal, wake, mic, speech, voice, sound, desk)
}

/// The ports with the keys and folders of `store`.
#[allow(clippy::too_many_arguments)]
pub fn ports_in(
    store: Store,
    opts: &Options,
    internal: Sender<Internal>,
    wake: Wake,
    mic: Box<dyn MicSource>,
    speech: Box<dyn Speech>,
    voice: session::SharedVoice,
    sound: Box<dyn wakesound::SoundMeter>,
    desk: Box<dyn DeskPort>,
) -> Result<Ports, String> {
    let host = crate::brainhost::BrainHost::new().with_log_path(store.brain_log);
    let brain = brain::BrainWorker::spawn(host, internal.clone(), wake.clone())?;
    let speech_models = speech::SpeechWorker::spawn(internal.clone(), wake.clone())?;
    let updates = crate::update::UpdateWorker::spawn(internal.clone(), wake.clone())?;
    // "Export diagnostics" (Settings > About): the Save-as dialog and the
    // brain's one-shot export run on the port's own thread.
    let diag = crate::diag_export::worker(
        &std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("heffy.exe")),
        internal.clone(),
        wake.clone(),
    );
    let connect = connect::ConnectWorker::spawn(internal, wake.clone())?;
    let fake = opts.fake;
    Ok(Ports {
        brain: Box::new(brain),
        sessions: session::factory(fake, wake, voice),
        mic,
        speech,
        sound,
        desk,
        keys: store.keys,
        cursor: Box::new(platform::cursor),
        clipboard: Box::new(platform::copy_text),
        microphones: Box::new(crate::audio::list_inputs),
        speech_models: Box::new(speech_models),
        connect: Box::new(connect),
        updates: Box::new(updates),
        diag,
        data_dir: store.data_dir,
        local_dir: store.local_dir,
    })
}

/// The WASAPI microphone, its events to the UI thread.
#[cfg(windows)]
fn real_mic(internal: Sender<Internal>, wake: Wake) -> Box<dyn MicSource> {
    use crate::audio::MicEvent;
    crate::audio::mic_with_events(Box::new(move |e| {
        let msg = match e {
            MicEvent::Opened { muted, .. } => MicMsg::Opened { muted },
            MicEvent::Stalled { .. } => MicMsg::Stalled,
            MicEvent::Recovered => MicMsg::Recovered,
            MicEvent::Failed(why) => MicMsg::Failed(why),
            MicEvent::UsingDefault { .. } | MicEvent::Switched { .. } => {
                log("mic: switched device");
                return;
            }
        };
        if internal.send(Internal::Mic { generation: 0, msg }).is_ok() {
            wake();
        }
    }))
}

pub fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--headless-test" || a == "--self-test") {
        return headless::run(args);
    }
    let (opts, _) = parse_options(args)?;
    platform::dpi_aware();
    applog::init(&applog::default_path());
    #[cfg(windows)]
    let Some(instance) = platform::acquire() else {
        log("another Heffy runs: asked it to open its panel");
        return Ok(());
    };
    #[cfg(windows)]
    if let Some(n) = &instance.notice {
        log(n);
    }
    #[cfg(windows)]
    platform::raise_priority();
    // After the single-instance guard: a second launch has already asked the
    // running Heffy to open its panel, and only this first instance checks
    // that this PC can run the app.
    crate::preflight::startup_gate(args);
    #[cfg(windows)]
    return run_app(opts, instance.notice.clone());
    #[cfg(not(windows))]
    run_app(opts)
}

/// First run (no settings file yet): the talk key that suits this PC
/// (Ctrl+Shift+Space when a CJK input method owns Ctrl+Space).
#[cfg(windows)]
fn first_run_talk_key() -> Option<String> {
    let dir = crate::settings::data_dir();
    if dir.join(crate::settings::FILE).exists() {
        return None;
    }
    let (talk, notice) = crate::hotkeys::platform_default_talk();
    // The installer's page asks whether Heffy should start with Windows
    // (on by default); use that answer for a new profile, not the app's
    // off default that would undo it on the first start. Seal the install
    // stamp too, so later edits of the unprotected marker are ignored.
    let (launch_at_login, installer_stamp) = match crate::autostart::setup_choice() {
        Some((on, stamp)) => (on, stamp),
        None => (Settings::new_install().launch_at_login, None),
    };
    let s = Settings {
        talk_shortcut: talk,
        launch_at_login,
        installer_stamp,
        ..Settings::new_install()
    };
    // The protected copy first (U3-2), so the first start asks nothing;
    // never over one that is there (the file alone was removed).
    let service = crate::keys::KeyStore::new().service().to_string();
    if crate::seal::vault::read(&service) == crate::seal::Stored::Missing {
        if let Err(e) = crate::seal::vault::write(&service, &s) {
            log(&format!("first run: {}", applog::kind(&e)));
        }
    }
    if let Err(e) = crate::settings::save_to(&dir, &s) {
        log(&format!("first run: {e}"));
    }
    notice
}

#[cfg(windows)]
fn run_app(mut opts: Options, instance_notice: Option<String>) -> Result<(), String> {
    opts.shell_pages = true;
    let first_notice = first_run_talk_key();
    let (atx, arx) = channel();
    let mut shell = crate::ui::Shell::new(atx.clone())?;
    let waker = shell.waker();
    let wake: Wake = Arc::new(move || waker.wake());
    let overlay = match crate::overlay::spawn(atx.clone()) {
        Ok(h) => Some(h),
        Err(e) => {
            log(&format!("overlay: {e}"));
            None
        }
    };
    // A second launch opens this one's panel: the shell shows it (the
    // controller only hears about pages the shell opened).
    let (second_tx, second_rx) = channel::<crate::contracts::UiAction>();
    platform::listen(second_tx, wake.clone());
    let (itx, irx) = channel();
    let voice: session::SharedVoice = Arc::new(Mutex::new(crate::audio::voice().ok()));
    let mic = real_mic(itx.clone(), wake.clone());
    let speech = Box::new(WinSpeech {
        speaker: None,
        tried: false,
        voice_name: None,
        rate: 1.0,
        voice: voice.clone(),
    });
    // S17: the output peak meter, read only while the wake stream is open.
    let sound: Box<dyn wakesound::SoundMeter> = {
        #[cfg(windows)]
        {
            Box::new(wakesound::OutputMeterPort::default())
        }
        #[cfg(not(windows))]
        {
            Box::new(wakesound::NoMeter)
        }
    };
    // S21: no listening for the name while Windows is locked or on the secure desktop.
    let desk: Box<dyn DeskPort> = Box::new(crate::desk::RealDesk::new());
    let ports = real_ports(&opts, itx.clone(), wake.clone(), mic, speech, voice, sound, desk)?;
    let mut ctl = Controller::new(opts, ports, arx, wake, (itx, irx));
    ctl.start();
    if let Some(n) = first_notice {
        ctl.add_notice(n);
    }
    if let Some(n) = instance_notice {
        ctl.add_notice(n);
    }
    let result = shell.run(|shell| {
        if second_rx.try_iter().count() > 0 {
            log("a second launch: open the panel");
            shell.show_panel();
            let _ = atx.send(crate::contracts::UiAction::OpenPanel);
        }
        ctl.tick();
        for e in ctl.take_effects() {
            if let Some(n) = apply(shell, overlay.as_ref(), e) {
                ctl.add_notice(n);
            }
        }
    });
    ctl.shutdown();
    if let Some(o) = &overlay {
        o.quit();
    }
    log("exit");
    result
}

#[cfg(not(windows))]
fn run_app(_: Options) -> Result<(), String> {
    Err("heffy runs on Windows; use --headless-test --fake elsewhere".into())
}

/// One effect on the real windows. Returns a notice for the panel.
#[cfg(windows)]
fn apply(shell: &mut crate::ui::Shell, overlay: Option<&crate::overlay::OverlayHandle>, e: Effect) -> Option<String> {
    match e {
        Effect::Render(v) => shell.render(&v),
        Effect::Overlay(c) => {
            if let Some(o) = overlay {
                o.send(c);
            }
        }
        Effect::ShowPanel => shell.show_panel(),
        Effect::HidePanel => shell.hide_panel(),
        Effect::ShowSettings => shell.show_settings(),
        Effect::ShowHistory => shell.show_history(),
        Effect::ShowOnboarding => shell.show_onboarding(),
        Effect::ShowConnect => shell.show_page(crate::ui::page::PageKind::Onboarding, Some("connect")),
        Effect::SetShortcuts { talk, open } => {
            if let Err(e) = shell.set_shortcuts(talk, open) {
                return Some(e);
            }
        }
        Effect::Notify { title, body } => shell.notify(&title, &body),
        Effect::LaunchAtLogin(on) => {
            if let Err(e) = crate::autostart::apply(on) {
                return Some(e);
            }
        }
        Effect::Quit => {
            if let Some(o) = overlay {
                o.quit();
            }
            shell.quit();
        }
    }
    None
}

/// Kept so the type is nameable in tests without Windows.
pub type ActionRx = Receiver<crate::contracts::UiAction>;

#[cfg(test)]
mod option_tests {
    use super::parse_options_in;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// U3-13: a release build takes no brain from its command line.
    #[test]
    fn a_release_build_takes_no_brain_from_its_command_line() {
        for a in [
            &["--brain", "ws://127.0.0.1:8799/v1/session"][..],
            &["--no-brain"],
            &["--fake", "--no-brain"],
        ] {
            let e = parse_options_in(&args(a), false).expect_err("refused");
            assert!(e.contains("debug builds only"), "{e}");
        }
        assert!(parse_options_in(&args(&["--fake"]), false).is_ok());
        assert!(parse_options_in(&args(&[]), false).is_ok());
        let (o, _) = parse_options_in(
            &args(&["--brain", "ws://127.0.0.1:8799/v1/session", "--no-brain"]),
            true,
        )
        .unwrap();
        assert!(
            o.no_brain && o.brain_url.is_some(),
            "a developer's build still takes them"
        );
    }
}
