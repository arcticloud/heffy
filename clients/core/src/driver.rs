//! The session on its own thread, for a long-lived GUI client.
//!
//! The OS backends are not `Send` (UI Automation lives in the COM apartment
//! of the thread that created it), so the [`Client`] is built and lives on
//! one session thread for the whole run. The UI talks to it through two
//! channels: [`Inbound`] requests in, [`SessionEvent`]s out. After pushing
//! events the thread calls the optional waker, so the UI thread can drain
//! them without polling.
//!
//! The loop: drain requests, poll the user-input monitor, pump the brain for
//! at most 20 ms, send a frame every second while a task runs or Live is on,
//! and a `client.state` every half second when it changed. When the brain
//! goes away it reconnects with backoff and says so with `Disconnected`
//! and `Connecting`; the macOS app restarts its session the same way.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::backend::Backends;
use crate::media::CapturedAudio;
use crate::privacy::TargetBinding;
use crate::protocol::{Point, Sound, WakeSensitivity, WakeStart, WakeTestStart};
use crate::session::{Client, ClientConfig, LedgerHook, LineHook, OwnerAuth, SessionEvent, TaskOp, UserMonitor};
use crate::transport::{Transport, WsTransport, loopback_addr};

/// What the UI asks of the session.
#[derive(Debug, Clone, PartialEq)]
pub enum Inbound {
    /// A typed request (`replay`: from History, started as a model task).
    Ask {
        text: String,
        replay: bool,
    },
    /// Do it for real on the Dry-run result of a request heard after the
    /// name: a replay the brain starts as a wake request again (every wake
    /// rule but the Heard question, which the person's click answered).
    AskHeardAgain {
        text: String,
    },
    /// The talk keys went down (the app's push-to-talk handler, nothing
    /// else): a new recording starts. Only this press may grant the launch
    /// authority before the release; Live and wake audio never send it.
    TalkStart,
    /// One microphone chunk, PCM16 24 kHz mono, with its captured sample bounds.
    Audio(CapturedAudio),
    /// Push to talk released; `pointer` in global points.
    AudioEnd {
        pointer: Option<Point>,
    },
    /// Follow-up answer recording for one open question (origin follow_up,
    /// bound to task, question and recording). Its audio is media kind 4,
    /// never push to talk.
    FollowUpStart {
        task_id: i64,
        question_id: String,
        recording_id: String,
    },
    FollowUpAudio {
        task_id: i64,
        question_id: String,
        recording_id: String,
        audio: CapturedAudio,
    },
    FollowUpEnd {
        task_id: i64,
        question_id: String,
        recording_id: String,
    },
    /// Discard the follow-up recording and close the question (Stop,
    /// timeout, lock, no answer): never an empty push-to-talk end.
    FollowUpCancel {
        task_id: i64,
        question_id: String,
        recording_id: String,
        reason: Option<String>,
    },
    LiveStart {
        provider: Option<String>,
        speak: bool,
    },
    LiveStop,
    /// Listen for the assistant's name (`wake.start`), only to a brain whose
    /// session.created says `wake` (S20). Not kept across a reconnect: the
    /// app asks the new brain itself. Wake audio is never buffered for
    /// push to talk and is dropped until this connection acknowledges it.
    WakeStart {
        words: Vec<String>,
        sensitivity: WakeSensitivity,
        talk_idle_s: Option<u32>,
    },
    WakeStop,
    WakeAudio(CapturedAudio),
    /// After `wake.ended {heard: true}`: was this computer playing sound
    /// while the name and the request were heard (`wake.sound`, S17).
    WakeSound(Sound),
    /// "Test the name" (`wake.test.start`), only to a brain whose
    /// session.created says `wake_test` (S20). Its audio is `WakeAudio`,
    /// which goes out only while this connection's brain says the test is
    /// on. Not kept across a reconnect.
    WakeTestStart {
        words: Vec<String>,
        sensitivity: WakeSensitivity,
    },
    WakeTestStop,
    /// The user's answer to a `ConfirmAsk`. The UI drops synthetic clicks
    /// before they get here.
    Confirm {
        id: String,
        ok: bool,
    },
    /// B2: the client's voice answer readiness, real output-level verdict and
    /// the wall-clock interval it covers for an open confirmation
    /// (`confirm.voice`). `ready` listening only when the brain allowed a
    /// spoken answer and the question finished playing.
    ConfirmVoice {
        id: String,
        ready: bool,
        sound: Sound,
        sound_from: Option<Instant>,
        sound_to: Option<Instant>,
    },
    /// The Stop button: like Esc twice.
    Stop,
    /// Clear a stop without a new request.
    Resume,
    /// Planner memory. The driver sends it again after every reconnect.
    Memory(String),
    /// The routines of instant commands the app saved (the app sends them
    /// again after every connect).
    LocalRoutines(Vec<crate::protocol::brain::LocalRoutine>),
    InsertAnswer(String),
    Task {
        op: TaskOp,
        task_id: Value,
    },
    /// Where the pointer is and which app instance is frontmost. The driver
    /// keeps the latest and reports it in `client.state` when it changes.
    ClientState {
        pointer: Point,
        frontmost: Option<TargetBinding>,
    },
    Shutdown,
}

/// Called after events were pushed; wakes the UI thread.
pub type Waker = Arc<dyn Fn() + Send + Sync>;
/// Makes the owner proof of one connection, called after the socket opened
/// and before anything is sent. Err: the listener is not the brain the app
/// started (S5); nothing goes to it and the driver tries again later.
pub type OwnerSource = Box<dyn FnMut(Option<(SocketAddr, SocketAddr)>) -> Result<OwnerAuth, String> + Send>;
/// Plays PCM16 24 kHz mono on the session thread.
pub type VoicePlayer = Box<dyn FnMut(&[u8]) + Send>;

pub struct DriverOptions {
    /// A fresh owner proof for every connection (the brain accepts a nonce
    /// once). None: no owner proof (a brain the app did not start).
    pub owner: Option<OwnerSource>,
    /// Plays the Live model's voice; called on the session thread.
    pub voice: Option<VoicePlayer>,
    pub waker: Option<Waker>,
    /// How long the brain has to answer `session.create`.
    pub create_timeout: Duration,
    /// First wait before a reconnect; it doubles up to `retry_max`.
    pub retry_first: Duration,
    pub retry_max: Duration,
    /// Lines the client handles itself (drawing); runs on the session thread.
    pub line_hook: Option<LineHook>,
    /// The app's exactly-once ledger (issue #11); runs on the session thread.
    pub ledger_hook: Option<LedgerHook>,
    /// The frame for words just heard goes out this much after them, unless
    /// one of their commands runs first: a shortcut or an `open` needs no
    /// picture, and taking one lasts longer than the command.
    pub frame_after_words: Duration,
}

impl Default for DriverOptions {
    fn default() -> Self {
        DriverOptions {
            owner: None,
            voice: None,
            line_hook: None,
            ledger_hook: None,
            waker: None,
            create_timeout: Duration::from_secs(10),
            retry_first: Duration::from_millis(500),
            retry_max: Duration::from_secs(5),
            frame_after_words: Duration::from_millis(40),
        }
    }
}

/// The UI's end of a running session.
pub struct SessionHandle {
    pub tx: Sender<Inbound>,
    pub rx: Receiver<SessionEvent>,
    join: Option<JoinHandle<()>>,
}

impl SessionHandle {
    /// False when the session thread is gone.
    pub fn send(&self, msg: Inbound) -> bool {
        self.tx.send(msg).is_ok()
    }

    /// Every event that arrived since the last call, without waiting.
    pub fn drain(&self) -> Vec<SessionEvent> {
        self.rx.try_iter().collect()
    }

    /// Stop the session and wait for its thread (held input is released
    /// there, by the client's Drop). A connection still waiting for
    /// `session.created` finishes waiting first (`create_timeout`); drop
    /// the handle instead to leave without waiting.
    pub fn shutdown(mut self) {
        let _ = self.tx.send(Inbound::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Dropping the handle ends the session without waiting for it.
impl Drop for SessionHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(Inbound::Shutdown);
    }
}

/// Start a session with the brain at `url` (loopback `ws://` only) on its
/// own thread. `make_backends` runs on that thread first (initialize COM
/// there), then `make_monitor`; a monitor that fails is reported and the
/// session runs without takeover detection, as on macOS outside Drive.
pub fn spawn_session<B, M>(
    cfg: ClientConfig,
    url: &str,
    make_backends: B,
    make_monitor: M,
    opts: DriverOptions,
) -> Result<SessionHandle, String>
where
    B: FnOnce() -> Result<Backends, String> + Send + 'static,
    M: FnOnce() -> Result<UserMonitor, String> + Send + 'static,
{
    loopback_addr(url)?;
    let url = url.to_string();
    let connect = move || WsTransport::connect(&url, Duration::from_secs(5));
    spawn_session_with(cfg, connect, make_backends, make_monitor, opts)
}

/// [`spawn_session`] over any transport: `connect` opens a fresh one for
/// every (re)connection. Tests pass in-memory pairs.
pub fn spawn_session_with<T, C, B, M>(
    cfg: ClientConfig,
    connect: C,
    make_backends: B,
    make_monitor: M,
    opts: DriverOptions,
) -> Result<SessionHandle, String>
where
    T: Transport + 'static,
    C: FnMut() -> Result<T, String> + Send + 'static,
    B: FnOnce() -> Result<Backends, String> + Send + 'static,
    M: FnOnce() -> Result<UserMonitor, String> + Send + 'static,
{
    let (tx, inbound) = channel();
    let (events, rx) = channel();
    let out = Out {
        tx: events,
        waker: opts.waker.clone(),
    };
    let join = std::thread::Builder::new()
        .name("heffy-session".into())
        .spawn(move || {
            run(cfg, connect, make_backends, make_monitor, opts, inbound, out.clone());
            out.send(SessionEvent::Closed);
        })
        .map_err(|e| format!("cannot start the session thread: {e}"))?;
    Ok(SessionHandle {
        tx,
        rx,
        join: Some(join),
    })
}

/// The event channel and the waker, cloned into the client's sink.
#[derive(Clone)]
struct Out {
    tx: Sender<SessionEvent>,
    waker: Option<Waker>,
}

impl Out {
    fn send(&self, e: SessionEvent) {
        if self.tx.send(e).is_ok()
            && let Some(w) = &self.waker
        {
            w();
        }
    }
}

const PUMP: Duration = Duration::from_millis(20);
const FRAME_EVERY: Duration = Duration::from_secs(1);
/// How often the next frame is prepared while someone speaks to Heffy
/// (`Client::prepare_frame`): a scan of the window in use is good for a second.
const PREPARE_EVERY: Duration = Duration::from_millis(400);
const STATE_EVERY: Duration = Duration::from_millis(500);
/// Just after an `open`, the state is read this often, for this long: the
/// next command of the same sentence waits for the word that the app is in front.
const OPEN_STATE_EVERY: Duration = Duration::from_millis(100);
const OPEN_STATE_FOR: Duration = Duration::from_millis(1500);

/// When the next `client.state` is due after one that took `took` to read: a
/// starting app may answer slowly, and commands wait for the same thread.
fn state_every(opened: Option<Instant>, took: Duration, now: Instant) -> Duration {
    if opened.is_some_and(|at| now.saturating_duration_since(at) < OPEN_STATE_FOR) {
        (took * 4).clamp(OPEN_STATE_EVERY, STATE_EVERY)
    } else {
        STATE_EVERY
    }
}

/// After the last command (an MCP client's `act` runs outside a task), the
/// state goes on this long, past the session's focus settle (S11d).
pub const ACT_STATE: Duration = Duration::from_secs(5);

/// `client.state` (and with it the focused element of the app in front) is
/// read only while a task or Live runs, while the person talks with Heffy
/// (the words mean the app in front now, and they may have changed it by
/// hand since the last command), or just after a command ran; the user's own
/// asks report it once more (S11d).
pub fn reports_state(task: bool, live: bool, talking: bool, last_cmd: Option<Instant>, now: Instant) -> bool {
    task || live || talking || last_cmd.is_some_and(|t| now.saturating_duration_since(t) < ACT_STATE)
}
/// Held this long (from the first failed grab): the brain and the app are
/// told frames are held (S8). The client refuses screen lines from the
/// first failed grab on, without waiting for this (U3-7).
pub const HOLD_AFTER: Duration = Duration::from_secs(2);
/// Held without a break this long past that: the task stops and says why.
/// Until then it is paused, not ended: it goes on by itself when frames
/// flow again, so a page cannot end a task at will (U3-7).
pub const HOLD_STOP_AFTER: Duration = Duration::from_secs(300);
/// Held: more than half of the grabs of the last this long failed (a
/// budget, not a streak: one good frame does not clear it, U3-7).
pub const HOLD_WINDOW: Duration = Duration::from_secs(6);
/// This many holds begun within [`FLAP_WINDOW`] are reported as a hold that
/// comes and goes, even when none lasts [`HOLD_AFTER`].
pub const FLAPS: usize = 3;
pub const FLAP_WINDOW: Duration = Duration::from_secs(60);
/// The longest hold reason sent (protocol: maxLength 200).
const MAX_HOLD_REASON: usize = 200;
/// Frames the gate remembers (the session keeps fewer).
const GATE_FRAMES: usize = 64;

/// What a grab's outcome changes about the frame hold.
#[derive(Clone, Debug, PartialEq)]
pub enum HoldStep {
    Nothing,
    /// Held for [`HOLD_AFTER`], or on and off: why, and the session time
    /// the hold began.
    Held(String, f64),
    /// Frames go out again.
    Cleared,
    /// Held [`HOLD_STOP_AFTER`] past that: stop the task, saying why.
    Stop(String),
}

/// What the client knows about its own frames, read before every command
/// the brain sends (U3-7): the client itself refuses to act on the screen
/// while it cannot see it, whatever the brain does.
#[derive(Debug, Default)]
pub struct FrameGate {
    /// Refusing, and why: the last grab failed, or most grabs of late did.
    held: Option<String>,
    /// The last failed grab.
    last_fail: Option<Instant>,
    /// Frames that went out: sequence number and when, newest last.
    sent: std::collections::VecDeque<(u32, Instant)>,
}

/// A refused line's error.
pub const FRAMES_HELD: &str = "frames_held";

impl FrameGate {
    /// Frame `seq` went out at `at`.
    pub fn sent(&mut self, seq: u32, at: Instant) {
        self.sent.push_back((seq, at));
        while self.sent.len() > GATE_FRAMES {
            self.sent.pop_front();
        }
    }

    /// May the line `line`, mapped through frame `seq`, run now? Lines
    /// that do not act on the screen (waits, notes, drawings, `release`,
    /// `open`) always may. A line that moves the pointer, clicks, scrolls,
    /// presses keys or types is refused while frames are held, and when its
    /// frame was taken before the last failed grab (the screen may have
    /// changed into what was held).
    pub fn check(&self, line: &str, seq: Option<u32>) -> Result<(), String> {
        use crate::lines::Line;
        let Ok(parsed) = crate::lines::parse(line) else {
            return Ok(());
        };
        if !parsed.posts_input() || matches!(parsed, Line::Release { .. } | Line::Open { .. } | Line::System(_)) {
            return Ok(());
        }
        if let Some(why) = &self.held {
            return Err(format!(
                "{FRAMES_HELD}: Heffy cannot see the screen safely ({why}); it acts on nothing until it can"
            ));
        }
        if let Some(fail) = self.last_fail {
            let at = seq.and_then(|s| self.sent.iter().rev().find(|(n, _)| *n == s).map(|(_, at)| *at));
            if at.is_none_or(|at| at < fail) {
                return Err(format!(
                    "{FRAMES_HELD}: this line maps through a frame taken before the screen was last held; look again"
                ));
            }
        }
        Ok(())
    }

    fn set(&mut self, held: Option<String>, failed_at: Option<Instant>) {
        self.held = held;
        if failed_at.is_some() {
            self.last_fail = failed_at;
        }
    }
}

fn locked(g: &std::sync::Mutex<FrameGate>) -> std::sync::MutexGuard<'_, FrameGate> {
    g.lock().unwrap_or_else(|e| e.into_inner())
}

/// The frame hold (S8, U3-7): which grabs failed, from which on frames are
/// held, when to tell, and when a hold has lasted so long that the task
/// stops. Feeds the [`FrameGate`].
#[derive(Debug, Default)]
pub struct HoldWatch {
    /// Grabs in the current recovery window.
    grabs: std::collections::VecDeque<(Instant, bool)>,
    /// Held since (when, session time), from the first failed grab.
    since: Option<(Instant, f64)>,
    /// The latest reason.
    why: String,
    /// When each hold of the last [`FLAP_WINDOW`] began.
    starts: std::collections::VecDeque<Instant>,
    reported: bool,
    stopped: bool,
    gate: Arc<std::sync::Mutex<FrameGate>>,
}

impl HoldWatch {
    /// The gate the session's line hook reads.
    pub fn gate(&self) -> Arc<std::sync::Mutex<FrameGate>> {
        self.gate.clone()
    }

    /// Frame `seq` went out at `now`.
    pub fn frame_sent(&self, seq: u32, now: Instant) {
        locked(&self.gate).sent(seq, now);
    }

    /// A grab at `now` (session time `t`): Ok when a frame went out, Err
    /// with why when none could.
    pub fn grab(&mut self, outcome: Result<(), String>, now: Instant, t: f64) -> HoldStep {
        let ok = outcome.is_ok();
        if let Err(why) = outcome {
            self.why = hold_reason(&why);
        }
        self.grabs.push_back((now, ok));
        while self
            .grabs
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) >= HOLD_WINDOW)
        {
            self.grabs.pop_front();
        }
        let fails = self.grabs.iter().filter(|(_, ok)| !ok).count();
        let held = !ok || fails * 2 > self.grabs.len();
        if !held {
            self.since = None;
        } else if self.since.is_none() {
            self.since = Some((now, t));
            self.starts.push_back(now);
        }
        while self
            .starts
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) >= FLAP_WINDOW)
        {
            self.starts.pop_front();
        }
        // Remember repeated holds for a minute, but a clean window ends
        // the pause. Block locally for as long as we tell the brain to
        // wait. Only a sustained hold advances the stop timer above.
        let flapping = fails != 0 && self.starts.len() >= FLAPS;
        locked(&self.gate).set((held || flapping).then(|| self.why.clone()), (!ok).then_some(now));
        let held_for = self.since.map(|(at, _)| now.saturating_duration_since(at));
        if !self.reported && (held_for.is_some_and(|d| d >= HOLD_AFTER) || flapping) {
            self.reported = true;
            let why = if held_for.is_some_and(|d| d >= HOLD_AFTER) {
                self.why.clone()
            } else {
                format!("on and off: {}", self.why)
                    .chars()
                    .take(MAX_HOLD_REASON)
                    .collect()
            };
            return HoldStep::Held(why, self.since.map_or(t, |(_, at)| at));
        }
        if self.reported && !held && !flapping {
            self.reported = false;
            self.stopped = false;
            return HoldStep::Cleared;
        }
        if self.reported && !self.stopped && held_for.is_some_and(|d| d >= HOLD_AFTER + HOLD_STOP_AFTER) {
            self.stopped = true;
            return HoldStep::Stop(self.why.clone());
        }
        HoldStep::Nothing
    }

    /// The task ended or was stopped: no hold to report any more, and no
    /// line is refused for it.
    pub fn reset(&mut self) -> HoldStep {
        let was = self.reported;
        let gate = self.gate.clone();
        *self = HoldWatch::default();
        self.gate = gate;
        {
            let mut g = locked(&self.gate);
            g.held = None;
            g.last_fail = None;
        }
        if was { HoldStep::Cleared } else { HoldStep::Nothing }
    }
}

/// A capture error as a `frames_held` reason the brain accepts: one line
/// of printable text (control, format, blank and whitespace characters
/// become one space), at most [`MAX_HOLD_REASON`] characters, never empty.
fn hold_reason(why: &str) -> String {
    let spaced: String = why
        .chars()
        .map(|c| {
            if c.is_control()
                || c.is_whitespace()
                || crate::session::is_format_char(c)
                || crate::safety::is_blank_char(c)
            {
                ' '
            } else {
                c
            }
        })
        .collect();
    let line = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return "no frame could be taken safely".into();
    }
    line.chars()
        .take(MAX_HOLD_REASON)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Act on a hold step: tell the brain (client.state), the app, and stop
/// the task when it has waited long enough.
fn on_hold<T: Transport>(c: &mut Client<T>, step: HoldStep, out: &Out) -> Result<(), String> {
    match step {
        HoldStep::Nothing => Ok(()),
        HoldStep::Held(why, since) => {
            c.frames_held = Some((why.clone(), since));
            out.send(SessionEvent::FramesHeld(Some(why)));
            c.report_state(None).map(drop)
        }
        HoldStep::Cleared => {
            c.frames_held = None;
            out.send(SessionEvent::FramesHeld(None));
            c.report_state(None).map(drop)
        }
        HoldStep::Stop(why) => {
            out.send(SessionEvent::Error {
                code: "frames_held".into(),
                message: format!(
                    "Stopped: no screenshot could be taken safely for {} minutes ({why}). The agent does not act on an old one.",
                    (HOLD_AFTER + HOLD_STOP_AFTER).as_secs() / 60
                ),
            });
            c.user_stop()
        }
    }
}

/// The outcome of `capture_once` for the hold watch: a frame went out, or
/// why not. Nothing when no grab was tried (stopped).
fn grab_outcome<T: Transport>(c: &Client<T>, r: &Result<bool, String>) -> Option<Result<(), String>> {
    match r {
        Ok(true) => Some(Ok(())),
        Ok(false) if c.stopped() => None,
        Ok(false) => Some(Err("no frame could be taken safely".into())),
        Err(e) => Some(Err(e.clone())),
    }
}

/// How long a request waits for a frame that is held (N1), and how often it
/// asks again meanwhile.
const FRESH_WAIT: Duration = Duration::from_millis(2500);
const FRESH_RETRY: Duration = Duration::from_millis(300);

/// Why the connected loop ended.
enum Exit {
    Shutdown,
    Lost(String),
}

/// What the driver keeps across connections.
#[derive(Default)]
struct Kept {
    pointer: Option<Point>,
    frontmost: Option<TargetBinding>,
    memory: Option<String>,
    hold: HoldWatch,
    /// A request said after the name is waiting for a frame taken after
    /// it: why there is none yet (N1 for the wake word).
    wake_unframed: Option<String>,
    /// When that frame is taken ([`DriverOptions::frame_after_words`]).
    frame_due: Option<Instant>,
    frame_after_words: Duration,
    /// Push to talk now (N1).
    talk: Talk,
}

/// One push-to-talk utterance. A frame taken at its start lets its sound
/// stream to the brain (which transcribes early); without one the sound is
/// kept here and goes out only after a frame at the end, or not at all.
#[derive(Default)]
enum Talk {
    #[default]
    Idle,
    /// The keys are down (`Inbound::TalkStart`), no sound yet.
    Pressed,
    Streaming,
    Buffered(Vec<CapturedAudio>),
    /// Part of the sentence was lost offline. Ignore the tail until release.
    Interrupted,
    /// Stop came while the keys were held: what was kept is gone, the tail
    /// is ignored, and the release ends the recording empty.
    Discarded,
}

impl Talk {
    /// The keys are down and what is said will be a request.
    fn recording(&self) -> bool {
        matches!(self, Talk::Pressed | Talk::Streaming | Talk::Buffered(_))
    }
}

fn run<T, C, B, M>(
    cfg: ClientConfig,
    mut connect: C,
    make_backends: B,
    make_monitor: M,
    mut opts: DriverOptions,
    inbound: Receiver<Inbound>,
    out: Out,
) where
    T: Transport + 'static,
    C: FnMut() -> Result<T, String>,
    B: FnOnce() -> Result<Backends, String>,
    M: FnOnce() -> Result<UserMonitor, String>,
{
    let backends = match make_backends() {
        Ok(b) => b,
        Err(message) => {
            out.send(SessionEvent::Error {
                code: "backends".into(),
                message,
            });
            return;
        }
    };
    let monitor = match make_monitor() {
        Ok(m) => Some(m),
        Err(message) => {
            out.send(SessionEvent::Error {
                code: "monitor".into(),
                message: format!("takeover detection is off: {message}"),
            });
            None
        }
    };
    let mut parts = Some((backends, monitor));
    let mut client: Option<Client<T>> = None;
    let mut kept = Kept {
        frame_after_words: opts.frame_after_words,
        ..Kept::default()
    };
    let mut attempt: u32 = 0;
    loop {
        attempt = attempt.saturating_add(1);
        out.send(SessionEvent::Connecting { attempt });
        let gate = kept.hold.gate();
        let reason = match open(&cfg, &mut connect, &mut parts, &mut client, &mut opts, &gate, &out) {
            Ok(c) => {
                attempt = 0;
                match serve(c, &inbound, &mut kept, &out) {
                    Exit::Shutdown => break,
                    Exit::Lost(why) => why,
                }
            }
            Err(why) => why,
        };
        if !matches!(kept.talk, Talk::Idle | Talk::Discarded) {
            // Neither a previous session's frame nor its buffered sound
            // can be used to start a request in a new session.
            kept.talk = Talk::Interrupted;
        }
        if let Some(c) = client.as_mut() {
            c.link_lost();
        }
        let shift = attempt.saturating_sub(1).min(16);
        let wait = opts.retry_first.saturating_mul(1 << shift).min(opts.retry_max);
        out.send(SessionEvent::Disconnected {
            reason,
            retry_in: Some(wait),
        });
        if offline(wait, &inbound, client.as_mut(), &mut kept, &out) {
            break;
        }
    }
    // Shutdown: the client's Drop lets go of anything held.
    drop(client);
}

/// Connect, build the client on the first success, and start the session.
fn open<'a, T, C>(
    cfg: &ClientConfig,
    connect: &mut C,
    parts: &mut Option<(Backends, Option<UserMonitor>)>,
    client: &'a mut Option<Client<T>>,
    opts: &mut DriverOptions,
    gate: &Arc<std::sync::Mutex<FrameGate>>,
    out: &Out,
) -> Result<&'a mut Client<T>, String>
where
    T: Transport,
    C: FnMut() -> Result<T, String>,
{
    let mut t = connect()?;
    // Asked once the socket is open (S5); a listener that is refused is
    // hung up on at once, with nothing written to it.
    let owner = match opts.owner.as_mut().map(|o| o(t.endpoints())) {
        Some(Err(e)) => {
            t.close();
            return Err(e);
        }
        Some(Ok(o)) => Some(o),
        None => None,
    };
    let c = match client {
        Some(c) => {
            c.replace_transport(t);
            c
        }
        None => {
            let (backends, monitor) = parts.take().ok_or("the session lost its backends")?;
            let mut c = Client::new(cfg.clone(), t, backends);
            if let Some(m) = monitor {
                c.set_user_monitor(m);
            }
            let sink = out.clone();
            c.set_event_sink(Box::new(move |e| sink.send(e)));
            if let Some(voice) = opts.voice.take() {
                c.set_voice_sink(voice);
            }
            // U3-7: every line passes the frame gate first, then the app's
            // own lines (drawing) go to its hook.
            let mut inner = opts.line_hook.take();
            let gate = gate.clone();
            c.set_line_hook(Box::new(move |cmd, ctx| {
                if let Err(e) = locked(&gate).check(&cmd.line, cmd.frame_seq.or(cmd.seq)) {
                    return Some(Err(e));
                }
                inner.as_mut().and_then(|h| h(cmd, ctx))
            }));
            // The app's exactly-once ledger (issue #11) answers a repeated
            // step before the session runs it.
            if let Some(ledger) = opts.ledger_hook.take() {
                c.set_ledger(ledger);
            }
            client.insert(c)
        }
    };
    if owner.is_some() {
        c.cfg.owner = owner;
    }
    c.start(opts.create_timeout)?;
    Ok(c)
}

/// The connected loop.
fn serve<T: Transport>(c: &mut Client<T>, inbound: &Receiver<Inbound>, kept: &mut Kept, out: &Out) -> Exit {
    if let Some(text) = kept.memory.clone()
        && let Err(e) = c.set_memory(&text)
    {
        return Exit::Lost(e);
    }
    // A request after the name belongs to the brain it was heard by.
    kept.wake_unframed = None;
    kept.frame_due = None;
    let mut wake_seen = c.wake_requests();
    let mut last_frame: Option<Instant> = None;
    let mut last_prepared: Option<Instant> = None;
    let mut last_state = Instant::now();
    let mut state_took = Duration::ZERO;
    let mut last_cmd: Option<Instant> = None;
    let mut was_busy = false;
    let mut after_cmd: Option<Instant> = None;
    let mut after_frames = 0;
    loop {
        let ran_before = c.last_command_finished();
        loop {
            let msg = match inbound.try_recv() {
                Ok(m) => m,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Exit::Shutdown,
            };
            if msg == Inbound::Shutdown {
                return Exit::Shutdown;
            }
            let result = request(c, msg, kept, out, &mut last_frame);
            if let Err(e) = check(c, result, "client", out) {
                return e;
            }
        }
        let polled = c.poll_user().map(drop);
        if let Err(e) = check(c, polled, "client", out) {
            return e;
        }
        let pumped = c.pump(PUMP);
        // A request heard after the name waits for a frame taken after it,
        // whether or not the app reports its sound (its microphone may have
        // been muted or the person away): until one goes out, a yes to the
        // brain's "Heard: ..." question is a no (`request`).
        if c.wake_requests() != wake_seen {
            wake_seen = c.wake_requests();
            kept.wake_unframed
                .get_or_insert_with(|| "no frame since the request after the name".into());
        }
        if let Err(e) = check(c, pumped.map(drop), "brain", out) {
            return e;
        }
        // While the person still speaks, the frame their request will need
        // gets ready, so the request does not wait for it.
        if !(c.hearing() || kept.talk.recording()) {
            last_prepared = None;
        } else if last_prepared.is_none_or(|t| t.elapsed() >= PREPARE_EVERY) {
            last_prepared = Some(Instant::now());
            c.prepare_frame();
        }
        let busy = c.busy();
        let now = Instant::now();
        if busy {
            last_cmd = Some(now);
        } else if was_busy || c.last_command_finished() != ran_before {
            // A short command batch can finish inside one pump call.
            last_cmd = Some(now);
            after_cmd = Some(now);
            after_frames = 0;
            kept.frame_due = None; // the frames after the command show more
        }
        was_busy = busy;
        if !busy && kept.frame_due.is_some_and(|at| now >= at) {
            kept.frame_due = None;
            // The brain waits for a current frame before planning on screen.
            // A held frame does not prevent a request to open an app.
            let framed = try_fresh(c, kept, out, &mut last_frame, FRESH_WAIT).map(|why| {
                if why.is_some() {
                    kept.wake_unframed = why;
                }
            });
            if let Err(e) = check(c, framed, "client", out) {
                return e;
            }
        }
        let after_due = after_cmd.is_some_and(|at| {
            let elapsed = now.saturating_duration_since(at);
            match after_frames {
                0 => elapsed >= Duration::from_millis(120),
                1 => elapsed >= Duration::from_millis(350),
                _ => false,
            }
        });
        // The heartbeat never gets in the way of a command: not while the
        // words just heard may still start one, nor right after one ran.
        let quiet_now = kept.frame_due.is_some() || (after_cmd.is_some() && after_frames == 0);
        let running = c.task_running() || c.live_on();
        if after_due || (running && !quiet_now && last_frame.is_none_or(|t| t.elapsed() >= FRAME_EVERY)) {
            if after_due {
                after_frames += 1;
            }
            let captured = c.capture_once();
            last_frame = Some(Instant::now());
            if matches!(captured, Ok(true)) {
                kept.hold.frame_sent(c.frame_seq(), Instant::now());
                kept.wake_unframed = None;
            }
            let step = match grab_outcome(c, &captured) {
                Some(o) if !c.link_broken() => kept.hold.grab(o, Instant::now(), c.now()),
                _ => HoldStep::Nothing,
            };
            if let Err(e) = quiet(c, captured.map(drop), out) {
                return e;
            }
            let held = on_hold(c, step, out);
            if let Err(e) = check(c, held, "client", out) {
                return e;
            }
        } else if !running {
            let step = kept.hold.reset();
            let cleared = on_hold(c, step, out);
            if let Err(e) = check(c, cleared, "client", out) {
                return e;
            }
        }
        if last_state.elapsed() >= state_every(c.last_opened(), state_took, Instant::now())
            && reports_state(c.task_running(), c.live_on(), c.talking(), last_cmd, Instant::now())
        {
            last_state = Instant::now();
            // Only on change, and the pointer only coarsely, to keep traffic
            // low (as on macOS). Without a UI report the session reads the
            // pointer and the app in front from the capture backend.
            let ui = kept.pointer.map(|p| (p, kept.frontmost));
            let sent = c.report_state(ui).map(drop);
            state_took = last_state.elapsed();
            if let Err(e) = check(c, sent, "client", out) {
                return e;
            }
        }
    }
}

/// A frame now, for a request about the screen, so the planner never starts
/// from a stale one (N1): a held frame is asked for again every
/// [`FRESH_RETRY`] for up to `wait`. Each grab is told to the hold watch
/// (U3-7), and a frame that went out is one a request after the name may
/// start on. None: a frame went out; Some: why none did.
fn try_fresh<T: Transport>(
    c: &mut Client<T>,
    kept: &mut Kept,
    out: &Out,
    last_frame: &mut Option<Instant>,
    wait: Duration,
) -> Result<Option<String>, String> {
    let started = Instant::now();
    loop {
        let captured = c.capture_once();
        *last_frame = Some(Instant::now());
        if matches!(captured, Ok(true)) {
            kept.hold.frame_sent(c.frame_seq(), Instant::now());
            kept.wake_unframed = None;
        }
        if let Some(o) = grab_outcome(c, &captured).filter(|_| !c.link_broken()) {
            let step = kept.hold.grab(o, Instant::now(), c.now());
            on_hold(c, step, out)?;
        }
        match captured {
            Ok(true) => return Ok(None),
            Err(e) if c.link_broken() => return Err(e),
            Err(e) if started.elapsed() + FRESH_RETRY < wait => {
                out.send(SessionEvent::Log(format!("no frame yet: {e}")));
                std::thread::sleep(FRESH_RETRY);
            }
            Err(e) => return Ok(Some(e)),
            Ok(false) if c.stopped() => return Ok(Some("stopped".into())),
            Ok(false) => return Ok(Some("nothing on screen may be shown in this mode".into())),
        }
    }
}

/// N1: a request the user made is not sent without a current frame; the
/// user hears why.
fn refuse(out: &Out, why: &str) {
    out.send(SessionEvent::Error {
        code: "no_frame".into(),
        message: format!("Not sent: Heffy has no current picture of the screen ({why})."),
    });
}

/// One UI request while connected.
fn request<T: Transport>(
    c: &mut Client<T>,
    msg: Inbound,
    kept: &mut Kept,
    out: &Out,
    last_frame: &mut Option<Instant>,
) -> Result<(), String> {
    // The user asks now: where they point and what has focus, once (idle,
    // nothing else reads it: S11d), then a fresh frame (N1).
    let ui = kept.pointer.map(|p| (p, kept.frontmost));
    match msg {
        Inbound::Ask { text, replay } => {
            c.resume();
            c.report_state(ui)?;
            if let Some(why) = try_fresh(c, kept, out, last_frame, FRESH_WAIT)? {
                refuse(out, &why);
                Ok(())
            } else if replay {
                c.send_replay(&text)
            } else {
                c.send_text(&text)
            }
        }
        Inbound::AskHeardAgain { text } => {
            c.resume();
            c.report_state(ui)?;
            if let Some(why) = try_fresh(c, kept, out, last_frame, FRESH_WAIT)? {
                refuse(out, &why);
                Ok(())
            } else {
                c.send_heard_replay(&text)
            }
        }
        Inbound::TalkStart => {
            // A new press: a recording Stop discarded is over even if its
            // release never came.
            if matches!(kept.talk, Talk::Idle | Talk::Discarded) {
                kept.talk = Talk::Pressed;
            }
            c.begin_talk();
            // The brain learns this recording's number (`talk_recording`)
            // before it may start anything from it early.
            c.report_state(ui).map(drop)
        }
        Inbound::Audio(audio) if c.live_on() => c.send_audio_at(&audio),
        Inbound::Audio(audio) => {
            if matches!(kept.talk, Talk::Idle | Talk::Pressed) {
                kept.talk = Talk::Buffered(Vec::new());
                if try_fresh(c, kept, out, last_frame, Duration::ZERO)?.is_none() {
                    kept.talk = Talk::Streaming;
                }
            }
            match &mut kept.talk {
                Talk::Streaming => c.send_audio_at(&audio),
                Talk::Buffered(chunks) => {
                    chunks.push(audio);
                    Ok(())
                }
                Talk::Idle | Talk::Pressed | Talk::Interrupted | Talk::Discarded => Ok(()),
            }
        }
        Inbound::AudioEnd { pointer } => {
            let talk = std::mem::take(&mut kept.talk);
            if matches!(talk, Talk::Discarded) {
                return c.end_discarded_audio();
            }
            if matches!(talk, Talk::Interrupted) {
                out.send(SessionEvent::Error {
                    code: "offline".into(),
                    message: "The connection dropped while you were speaking. Please repeat your request.".into(),
                });
                return Ok(());
            }
            c.resume();
            c.report_state(ui)?;
            match try_fresh(c, kept, out, last_frame, FRESH_WAIT)? {
                None => {}
                // Its sound already went out after the frame of its start:
                // that frame stands.
                Some(why) if matches!(talk, Talk::Streaming) => {
                    out.send(SessionEvent::Log(format!("no frame at the end: {why}")));
                }
                Some(why) => {
                    refuse(out, &why);
                    return Ok(());
                }
            }
            if let Talk::Buffered(chunks) = talk {
                for audio in chunks {
                    c.send_audio_at(&audio)?;
                }
            }
            c.end_audio(pointer)
        }
        Inbound::FollowUpStart {
            task_id,
            question_id,
            recording_id,
        } => c.start_followup(task_id, &question_id, &recording_id),
        Inbound::FollowUpAudio { audio, .. } => c.send_followup_audio_at(&audio),
        Inbound::FollowUpEnd {
            task_id,
            question_id,
            recording_id,
        } => c.end_followup(task_id, &question_id, &recording_id),
        Inbound::FollowUpCancel {
            task_id,
            question_id,
            recording_id,
            reason,
        } => c.cancel_followup(task_id, &question_id, &recording_id, reason.as_deref()),
        Inbound::LiveStart { provider, speak } => {
            c.resume();
            kept.talk = Talk::default(); // the brain drops a recording when Live starts
            c.report_state(ui)?;
            if let Some(why) = try_fresh(c, kept, out, last_frame, FRESH_WAIT)? {
                refuse(out, &why);
                return Ok(());
            }
            c.start_live(provider, speak)
        }
        Inbound::LiveStop => c.stop_live(),
        Inbound::WakeStart {
            words,
            sensitivity,
            talk_idle_s,
        } => c.start_wake(&WakeStart {
            words,
            sensitivity: Some(sensitivity),
            talk_idle_s,
        }),
        Inbound::WakeStop => c.stop_wake(),
        Inbound::WakeAudio(audio) => c.send_wake_audio_at(&audio),
        Inbound::WakeTestStart { words, sensitivity } => c.start_wake_test(&WakeTestStart {
            words,
            sensitivity: Some(sensitivity),
        }),
        Inbound::WakeTestStop => c.stop_wake_test(),
        Inbound::WakeSound(sound) => {
            // Only the controller knows the microphone was open and unmuted.
            // Wait for its report before taking a frame or clearing a stop.
            if !c.take_wake_request() {
                return Ok(());
            }
            c.resume();
            c.send_wake_sound(sound)?;
            // The brain judges typing by the field that has the focus now.
            c.report_state(ui)?;
            kept.frame_due = Some(Instant::now() + kept.frame_after_words);
            Ok(())
        }
        // ... and a yes to it, while there is still no such frame, is a no.
        Inbound::Confirm { id, ok: true } if kept.wake_unframed.is_some() => {
            if let Some(why) = try_fresh(c, kept, out, last_frame, Duration::ZERO)? {
                refuse(out, &why);
                return c.answer_confirm(&id, false).map(drop);
            }
            c.answer_confirm(&id, true).map(drop)
        }
        Inbound::Confirm { id, ok } => c.answer_confirm(&id, ok).map(drop),
        Inbound::ConfirmVoice {
            id,
            ready,
            mut sound,
            sound_from,
            sound_to,
        } => {
            // S17: a spoken yes to a wake question needs a frame from after
            // the request, just like a click. Without one, report the output
            // level as unknown so the brain does not take the answer.
            if ready
                && sound == Sound::Silent
                && kept.wake_unframed.is_some()
                && let Some(why) = try_fresh(c, kept, out, last_frame, FRESH_WAIT)?
            {
                kept.wake_unframed = Some(why);
                sound = Sound::Unknown;
            }
            // The coverage interval stays the measured one; the brain compares
            // it with the answer audio timestamps and treats unknown as bad.
            let from = sound_from.map(|t| c.timestamp_at(t));
            let to = sound_to.map(|t| c.timestamp_at(t));
            c.send_confirm_voice(&id, ready, sound, from, to)
        }
        Inbound::Stop => {
            // Stop while the keys are held: none of this recording's sound
            // may start anything at the release, buffered or still to come.
            if matches!(kept.talk, Talk::Pressed | Talk::Buffered(_) | Talk::Streaming) {
                kept.talk = Talk::Discarded;
            }
            c.user_stop()
        }
        Inbound::Resume => {
            c.resume();
            // The app resumes for a request after the name that passed S17's
            // rule (S19); a stopped client took no frame for it, so it does
            // now.
            if kept.wake_unframed.is_some() {
                try_fresh(c, kept, out, last_frame, FRESH_WAIT)?;
            }
            Ok(())
        }
        Inbound::Memory(text) => {
            kept.memory = Some(text.clone());
            c.set_memory(&text)
        }
        Inbound::LocalRoutines(list) => c.set_local_routines(&list),
        Inbound::InsertAnswer(text) => {
            if !c.insert_answer(&text)? {
                out.send(SessionEvent::Log("nothing to insert".into()));
            }
            Ok(())
        }
        Inbound::Task { op, task_id } => c.task_action(op, &task_id),
        Inbound::ClientState { pointer, frontmost } => {
            kept.pointer = Some(pointer);
            kept.frontmost = frontmost;
            Ok(())
        }
        Inbound::Shutdown => Ok(()),
    }
}

/// A lost link ends the loop; any other error is reported and the session goes on.
fn check<T: Transport>(c: &Client<T>, r: Result<(), String>, code: &str, out: &Out) -> Result<(), Exit> {
    match r {
        Ok(()) => Ok(()),
        Err(e) if c.link_broken() => Err(Exit::Lost(e)),
        Err(message) => {
            out.send(SessionEvent::Error {
                code: code.into(),
                message,
            });
            Ok(())
        }
    }
}

/// Like [`check`], but a failed heartbeat frame is only a log line (it can
/// repeat every second while the screen is locked).
fn quiet<T: Transport>(c: &Client<T>, r: Result<(), String>, out: &Out) -> Result<(), Exit> {
    match r {
        Err(e) if !c.link_broken() => {
            out.send(SessionEvent::Log(format!("no frame: {e}")));
            Ok(())
        }
        other => check(c, other, "client", out),
    }
}

/// Wait `wait` before the next connection, answering the UI meanwhile.
/// True on shutdown.
fn offline<T: Transport>(
    wait: Duration,
    inbound: &Receiver<Inbound>,
    mut client: Option<&mut Client<T>>,
    kept: &mut Kept,
    out: &Out,
) -> bool {
    let deadline = Instant::now() + wait;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        let msg = match inbound.recv_timeout(left) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => return false,
            Err(RecvTimeoutError::Disconnected) => return true,
        };
        match msg {
            Inbound::Shutdown => return true,
            // The brain missed part of this utterance. Even if it connects
            // before release, the remaining audio alone is not a request.
            Inbound::Audio(_) => kept.talk = Talk::Interrupted,
            // A press while offline grants nothing; its audio is interrupted.
            Inbound::TalkStart => {}
            // A sound report for a request the lost brain will not start.
            // Listening for the name is asked again by the app once a new
            // brain says it can (S20): nothing of it is kept here.
            Inbound::LiveStop
            | Inbound::Confirm { .. }
            | Inbound::ConfirmVoice { .. }
            | Inbound::WakeAudio(_)
            | Inbound::WakeSound(_)
            | Inbound::WakeStart { .. }
            | Inbound::WakeStop
            | Inbound::LocalRoutines(_)
            | Inbound::WakeTestStart { .. }
            | Inbound::WakeTestStop => {}
            // A follow-up answer belongs to the connection that asked the
            // question: after a reconnect none of it goes to the new connection.
            Inbound::FollowUpStart { .. }
            | Inbound::FollowUpAudio { .. }
            | Inbound::FollowUpEnd { .. }
            | Inbound::FollowUpCancel { .. } => {}
            Inbound::ClientState { pointer, frontmost } => {
                kept.pointer = Some(pointer);
                kept.frontmost = frontmost;
            }
            Inbound::Memory(text) => kept.memory = Some(text),
            Inbound::Resume => {
                if let Some(c) = client.as_deref_mut() {
                    c.resume();
                }
            }
            Inbound::Stop => {
                if let Some(c) = client.as_deref_mut() {
                    let _ = c.user_stop(); // nothing to tell the brain; this stops locally
                }
            }
            Inbound::AudioEnd { .. } => {
                kept.talk = Talk::default();
                out.send(SessionEvent::Error {
                    code: "offline".into(),
                    message: "Not connected to the brain yet. Try again in a moment.".into(),
                });
            }
            Inbound::Ask { .. }
            | Inbound::AskHeardAgain { .. }
            | Inbound::LiveStart { .. }
            | Inbound::InsertAnswer(_)
            | Inbound::Task { .. } => out.send(SessionEvent::Error {
                code: "offline".into(),
                message: "Not connected to the brain yet. Try again in a moment.".into(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talk_started_offline_is_interrupted_until_release() {
        let (tx, inbound) = std::sync::mpsc::channel();
        let (events, rx) = std::sync::mpsc::channel();
        let out = Out {
            tx: events,
            waker: None,
        };
        let mut kept = Kept::default();
        tx.send(Inbound::Audio(vec![1; 960].into())).unwrap();
        tx.send(Inbound::Shutdown).unwrap();
        assert!(offline::<crate::transport::MemTransport>(
            Duration::from_secs(1),
            &inbound,
            None,
            &mut kept,
            &out
        ));
        assert!(matches!(kept.talk, Talk::Interrupted));

        tx.send(Inbound::AudioEnd { pointer: None }).unwrap();
        tx.send(Inbound::Shutdown).unwrap();
        assert!(offline::<crate::transport::MemTransport>(
            Duration::from_secs(1),
            &inbound,
            None,
            &mut kept,
            &out
        ));
        assert!(matches!(kept.talk, Talk::Idle));
        assert!(matches!(rx.try_recv().unwrap(), SessionEvent::Error { code, .. } if code == "offline"));
    }

    /// S11d: with no task, no Live and no command just run, the app in
    /// front is left alone: no focus read, no `client.state`.
    #[test]
    fn the_state_is_read_only_while_the_agent_works() {
        let now = Instant::now();
        assert!(!reports_state(false, false, false, None, now));
        assert!(reports_state(true, false, false, None, now));
        assert!(reports_state(false, true, false, None, now));
        assert!(reports_state(false, false, true, None, now), "the conversation is open");
        assert!(
            reports_state(false, false, false, Some(now), now + ACT_STATE / 2),
            "the focus after an MCP act"
        );
        assert!(!reports_state(false, false, false, Some(now), now + ACT_STATE * 2));
    }

    /// The command after an `open` hears within a tenth of a second that the
    /// app is in front; a slow answer never keeps the thread from commands.
    #[test]
    fn the_state_is_read_oftener_just_after_an_open() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(state_every(None, ms(5), now), STATE_EVERY);
        assert_eq!(state_every(Some(now), ms(5), now + ms(300)), ms(100));
        assert_eq!(state_every(Some(now), ms(60), now + ms(300)), ms(240));
        assert_eq!(state_every(Some(now), ms(900), now + ms(300)), STATE_EVERY);
        assert_eq!(state_every(Some(now), ms(5), now + OPEN_STATE_FOR), STATE_EVERY);
    }

    /// S8, U3-7: two seconds held tell the brain and the app, frames that
    /// flow again clear it, and only a hold without a break for minutes
    /// stops the task, by name.
    #[test]
    fn a_frame_hold_is_reported_cleared_and_stops_only_after_minutes() {
        let t0 = Instant::now();
        let at = |s: f64| t0 + Duration::from_secs_f64(s);
        let mut w = HoldWatch::default();
        let fail = || Err::<(), String>("focus on a password field without bounds".into());
        assert_eq!(w.grab(fail(), at(0.0), 50.0), HoldStep::Nothing);
        assert_eq!(w.grab(fail(), at(1.0), 51.0), HoldStep::Nothing);
        assert_eq!(
            w.grab(fail(), at(2.0), 52.0),
            HoldStep::Held("focus on a password field without bounds".into(), 50.0)
        );
        assert_eq!(w.grab(fail(), at(3.0), 53.0), HoldStep::Nothing, "said once");
        // One good frame is not enough: most of the last 6 s still failed.
        assert_eq!(w.grab(Ok(()), at(4.0), 54.0), HoldStep::Nothing);
        assert_eq!(w.grab(Ok(()), at(5.0), 55.0), HoldStep::Nothing);
        assert_eq!(w.grab(Ok(()), at(6.0), 56.0), HoldStep::Cleared);
        assert_eq!(w.grab(Ok(()), at(7.0), 57.0), HoldStep::Nothing);
        // A hold that lasts pauses; it stops the task only after minutes.
        let start = 70.0;
        let mut steps = vec![];
        let mut s = 0.0;
        while s < (HOLD_AFTER + HOLD_STOP_AFTER).as_secs_f64() {
            let step = w.grab(Err("x".repeat(500)), at(start + s), start + s);
            if let HoldStep::Held(why, _) = &step {
                assert_eq!(why.chars().count(), MAX_HOLD_REASON, "fits the protocol");
            }
            if step != HoldStep::Nothing {
                steps.push((s, step));
            }
            s += 1.0;
        }
        assert_eq!(steps.len(), 1, "{steps:?}");
        assert!(matches!(steps[0], (2.0, HoldStep::Held(_, _))));
        match w.grab(Err("still".into()), at(start + s), start + s) {
            HoldStep::Stop(why) => assert_eq!(why, "still"),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            w.grab(Err("still".into()), at(start + s + 1.0), 0.0),
            HoldStep::Nothing,
            "stopped once"
        );
        assert_eq!(w.reset(), HoldStep::Cleared);
        assert_eq!(w.reset(), HoldStep::Nothing);
        assert!(HOLD_AFTER <= Duration::from_secs(2) && HOLD_STOP_AFTER >= Duration::from_secs(120));
    }

    /// The brain refuses a `frames_held` that is empty, over 200 characters
    /// or not printable (`str.isprintable`), and with it the whole
    /// `client.state`, so it would never hear of the hold. A capture error
    /// is OS text ("...\r\n", a no-break space): the reason is cleaned.
    #[test]
    fn a_hold_reason_is_always_one_the_brain_accepts() {
        let t0 = Instant::now();
        let at = |s: f64| t0 + Duration::from_secs_f64(s);
        for (raw, want) in [
            ("The device is not ready.\r\n", "The device is not ready."),
            ("", "no frame could be taken safely"),
            (" \u{a0}\t\u{202E}\u{200B} ", "no frame could be taken safely"),
            (
                "Zugriff\u{a0}verweigert\u{2028}(0x80070005)\u{1b}[0m",
                "Zugriff verweigert (0x80070005) [0m",
            ),
        ] {
            let mut w = HoldWatch::default();
            w.grab(Err(raw.into()), at(0.0), 1.0);
            w.grab(Err(raw.into()), at(1.0), 2.0);
            let HoldStep::Held(why, _) = w.grab(Err(raw.into()), at(2.0), 3.0) else {
                panic!("{raw:?}")
            };
            assert_eq!(why, want, "{raw:?}");
            assert!(
                why.chars()
                    .all(|c| c == ' ' || !(c.is_control() || c.is_whitespace() || crate::session::is_format_char(c)))
            );
        }
    }

    /// U3-7: a page that lets one frame through now and then does not reset
    /// the hold (fail 1.9 s, pass once, repeat).
    #[test]
    fn one_good_frame_now_and_then_does_not_clear_a_hold() {
        let t0 = Instant::now();
        let at = |s: f64| t0 + Duration::from_secs_f64(s);
        let mut w = HoldWatch::default();
        let mut steps = vec![];
        for i in 0..60 {
            let ok = i % 3 == 2;
            let o = if ok { Ok(()) } else { Err("held".to_string()) };
            let step = w.grab(o, at(i as f64), i as f64);
            if step != HoldStep::Nothing {
                steps.push((i, step));
            }
        }
        assert_eq!(
            steps,
            vec![(2, HoldStep::Held("held".into(), 0.0))],
            "reported once, never cleared"
        );
    }

    /// Short recurring holds block input while reported. A full window of
    /// healthy captures clears both the report and the local refusal.
    #[test]
    fn a_hold_that_comes_and_goes_is_reported() {
        let t0 = Instant::now();
        let at = |s: f64| t0 + Duration::from_secs_f64(s);
        let mut w = HoldWatch::default();
        let mut steps = vec![];
        for i in 0..70 {
            let o = if i < 10 && i % 4 == 0 {
                Err("held".to_string())
            } else {
                Ok(())
            };
            let step = w.grab(o, at(i as f64), i as f64);
            if i >= 8 {
                assert_eq!(locked(&w.gate).held.is_some(), w.reported, "grab {i}");
            }
            if step != HoldStep::Nothing {
                steps.push((i, step));
            }
        }
        assert_eq!(
            steps,
            vec![
                (8, HoldStep::Held("on and off: held".into(), 8.0)),
                (14, HoldStep::Cleared)
            ]
        );
    }

    /// U3-7: the client itself refuses to act on the screen from the first
    /// failed grab, and refuses a line mapped through a frame from before
    /// the last failed grab; waits, releases and opening go through.
    #[test]
    fn the_client_refuses_screen_lines_while_it_cannot_see() {
        let t0 = Instant::now();
        let at = |s: f64| t0 + Duration::from_secs_f64(s);
        let mut w = HoldWatch::default();
        let gate = w.gate();
        let check = |line: &str, seq: Option<u32>| locked(&gate).check(line, seq);
        w.frame_sent(1, at(0.0));
        assert_eq!(w.grab(Ok(()), at(0.0), 0.0), HoldStep::Nothing);
        assert!(check("click 10 20", Some(1)).is_ok());
        assert_eq!(
            w.grab(Err("held".into()), at(1.0), 1.0),
            HoldStep::Nothing,
            "not told yet"
        );
        for line in [
            "click 10 20",
            "move 1 2",
            "type hello",
            "press Enter",
            "scroll 1 2 0 3",
            "drag 1 2 3 4",
            "press #3",
        ] {
            let e = check(line, Some(1)).unwrap_err();
            assert!(e.starts_with(FRAMES_HELD), "{line}: {e}");
        }
        for line in [
            "wait 100",
            "release all",
            "release mouse",
            "open notepad",
            "x-draw something",
        ] {
            assert!(check(line, Some(1)).is_ok(), "{line}");
        }
        // Frames flow again: a new frame's lines run, the old frame's do not.
        for i in 2..=6u32 {
            w.frame_sent(i, at(i as f64));
            w.grab(Ok(()), at(i as f64), i as f64);
        }
        assert!(check("click 10 20", Some(6)).is_ok());
        assert!(check("click 10 20", Some(1)).unwrap_err().starts_with(FRAMES_HELD));
        assert!(check("click 10 20", None).unwrap_err().starts_with(FRAMES_HELD));
        // The task ended: nothing is refused for that hold any more.
        w.reset();
        assert!(check("click 10 20", Some(1)).is_ok());
    }
}
