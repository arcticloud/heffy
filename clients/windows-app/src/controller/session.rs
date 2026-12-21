//! Real sessions: the core driver on its own thread, with the Windows
//! backends (or the fakes for `--fake`) created on that thread.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use heffy_client_core::driver::{DriverOptions, Inbound, OwnerSource, SessionHandle, spawn_session};
use heffy_client_core::fakes;
use heffy_client_core::session::{SessionEvent, UserMonitor};

use super::applog::log;
use super::ports::*;
use crate::contracts::VoiceSink;

/// Plays the Live model's voice; shared with `Speech::stop` for barge-in.
pub type SharedVoice = Arc<Mutex<Option<Box<dyn VoiceSink>>>>;

/// The Live model's voice is still playing out (GLM W4): Live has ended but
/// the end of its reply has not, so the wake word must not hear it yet.
pub fn voice_playing(voice: &SharedVoice) -> bool {
    voice
        .lock()
        .map(|v| v.as_ref().is_some_and(|v| v.is_playing()))
        .unwrap_or(true)
}

struct RealSession {
    handle: Option<SessionHandle>,
    tx: Sender<Inbound>,
    /// Signalled once this session's thread has ended.
    done: Option<Sender<()>>,
}

impl SessionPort for RealSession {
    fn sender(&self) -> Sender<Inbound> {
        self.tx.clone()
    }

    fn drain(&mut self) -> Vec<SessionEvent> {
        self.handle.as_ref().map(SessionHandle::drain).unwrap_or_default()
    }

    /// Joins the session thread off the UI thread (a connection still
    /// waiting for `session.created` can take its full timeout), then tells
    /// the next session it may install the input hooks.
    fn close(mut self: Box<Self>) {
        let handle = self.handle.take();
        let done = self.done.take();
        let _ = std::thread::Builder::new()
            .name("heffy-session-reaper".into())
            .spawn(move || {
                if let Some(h) = handle {
                    h.shutdown();
                }
                if let Some(d) = done {
                    let _ = d.send(());
                }
            });
    }
}

/// `fake`: the core's fake backends; nothing is captured or touched.
pub fn factory(fake: bool, wake: Wake, voice: SharedVoice) -> SessionFactory {
    // The previous session's "ended" signal: the input monitor is one per
    // process, and the old session's monitor unhooks globally when dropped.
    let mut previous: Option<Receiver<()>> = None;
    Box::new(move |plan: SessionPlan, owner: Option<OwnerSource>| {
        let (done_tx, done_rx) = channel();
        let prev = previous.replace(done_rx);
        let SessionPlan {
            cfg,
            url,
            background,
            target,
            line_hook,
            ledger_hook,
        } = plan;
        let make_backends = move || {
            if fake {
                return Ok(fakes::backends(target).0);
            }
            real_backends(target, background)
        };
        let make_monitor = move || -> Result<UserMonitor, String> {
            if fake {
                return Ok(Box::new(Vec::new));
            }
            if let Some(rx) = prev {
                let _ = rx.recv_timeout(Duration::from_secs(15));
            }
            real_monitor()
        };
        let voice = voice.clone();
        let w = wake.clone();
        let opts = DriverOptions {
            owner,
            voice: Some(Box::new(move |pcm: &[u8]| {
                if let Some(v) = lock(&voice).as_mut() {
                    v.play(pcm);
                }
            })),
            waker: Some(Arc::new(move || w())),
            line_hook,
            ledger_hook,
            ..DriverOptions::default()
        };
        let handle = spawn_session(cfg, &url, make_backends, make_monitor, opts)?;
        log("session thread started");
        let tx = handle.tx.clone();
        Ok(Box::new(RealSession {
            handle: Some(handle),
            tx,
            done: Some(done_tx),
        }) as Box<dyn SessionPort>)
    })
}

#[cfg(windows)]
fn real_backends(
    target: Option<heffy_client_core::privacy::TargetBinding>,
    background: bool,
) -> Result<heffy_client_core::backend::Backends, String> {
    heffy_windows::win::init()?;
    let mut b = heffy_windows::win::backends(target, background)?;
    // No frame while one of Heffy's windows shows in capture (S11c).
    b.capture = Box::new(crate::ui::shield::Guarded::new(
        b.capture,
        Box::new(crate::ui::shield::held_now),
    ));
    Ok(b)
}

#[cfg(not(windows))]
fn real_backends(
    _: Option<heffy_client_core::privacy::TargetBinding>,
    _: bool,
) -> Result<heffy_client_core::backend::Backends, String> {
    Err("the Windows backends need Windows; use --fake".into())
}

#[cfg(windows)]
fn real_monitor() -> Result<UserMonitor, String> {
    let m = heffy_windows::win::monitor::Monitor::start()?;
    Ok(Box::new(move || m.drain()))
}

#[cfg(not(windows))]
fn real_monitor() -> Result<UserMonitor, String> {
    Ok(Box::new(Vec::new))
}

#[cfg(test)]
mod voice_tests {
    use super::*;

    struct Sink(bool);
    impl VoiceSink for Sink {
        fn play(&mut self, _: &[u8]) {}
        fn flush(&mut self) {}
        fn is_playing(&self) -> bool {
            self.0
        }
    }

    #[test]
    fn the_end_of_a_live_reply_counts_as_heffy_speaking() {
        let voice: SharedVoice = Arc::new(Mutex::new(None));
        assert!(!voice_playing(&voice));
        *voice.lock().unwrap() = Some(Box::new(Sink(true)));
        assert!(voice_playing(&voice));
        *voice.lock().unwrap() = Some(Box::new(Sink(false)));
        assert!(!voice_playing(&voice));
    }
}
