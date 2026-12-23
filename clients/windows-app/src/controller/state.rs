//! The state machine: the port of macOS `AppState` (+ what `ClientSession`
//! tells the companion). Runs on the UI thread; `tick` drains the panel's
//! actions, the workers' messages and the session's events, and leaves what
//! the windows must do in [`Effect`]s.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use heffy_client_core::driver::Inbound;
use heffy_client_core::open::OpenKind;
use heffy_client_core::plan::Mapping;
use heffy_client_core::privacy::CaptureScope;
use heffy_client_core::protocol::{
    CAP_LIVE, CAP_VOICE_OUT, CAP_WAKE, InkDraw, Mode, NackScope, SayKind, Sound, Speaker as Who, TalkState,
    TaskUpdated, WakeSensitivity, WakeTestState,
};
use heffy_client_core::safety::ConfirmPolicy;
use heffy_client_core::session::{ClientConfig, SessionEvent};
use serde_json::{Value, json};

use super::applog::{self, log};
use super::book::{self, Memory, StepRec, TaskRec};
use super::ports::*;
use super::routines::{self, Recent, Routines};
use super::wakesound;
use crate::contracts::*;
use crate::history::History;

/// What stopped the brain, as far as the app knows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum NoBrain {
    /// A program that is not our brain holds its port (and the ports it
    /// moved to): its name when the TCP table says.
    Port(Option<String>),
    /// Our brain started and then exited: why.
    Stopped(String),
    /// It could not start: the line the host gave.
    Failed(String),
}

/// What the pill says while a request ends because the brain went away.
/// What a task that ended in Dry-run says, in the panel and the bubble.
pub const DRY_RUN_LINE: &str = "I only showed what I would do. I did not take any action.";
const DRY_RUN_LINE_RU: &str = "Я только показал, ничего не делал.";
/// The status pill's form of it: one line of at most 260 pt. The bubble
/// above the companion is not used, because it is marked "AI model" (S14d)
/// and these are Heffy's own words; the panel has the whole line.
pub const DRY_RUN_PILL: &str = "I only showed what I would do.";

/// What the launch step says once it opened something (TASK-OPEN-APP), and
/// the pill's short form ("Opened Microsoft Edge").
pub fn opened_line(kind: OpenKind, name: &str, button: Option<&str>) -> String {
    match kind {
        OpenKind::App if button.is_some() => {
            format!("Opened {name}. To let me work inside it, press {}.", button.unwrap())
        }
        OpenKind::App => format!(
            "Opened {name}. To let me work inside it, pick it in Settings \u{2192} General: set Share to Private: one app."
        ),
        OpenKind::Folder => format!("Opened your {name} folder."),
        _ => format!("Opened {name} in your browser."),
    }
}

/// The name a launch line shows: one line, no control characters, short.
fn shown_name(name: &str) -> String {
    cap(&heffy_client_core::safety::shown_text(name), 48)
}

const LOST_BRAIN: &str = "Lost the connection: ask again";

/// `client` in session.create.
pub const CLIENT_NAME: &str = concat!(
    "heffy-app/",
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);
/// The brain restarts by itself this many times before the app gives up.
pub const BRAIN_RETRIES: u32 = 3;
pub(super) const CLIENT_STATE_EVERY: Duration = Duration::from_millis(500);
const BRAIN_CHECK_EVERY: Duration = Duration::from_secs(5);
const INSERT_DELAY: Duration = Duration::from_millis(350);
/// After a command from outside a task (an MCP client's `act`), the app
/// stays busy this long: the next one may follow (S7g).
/// What the panel says while connected to a brain the app did not start
/// (`auto_start_brain = false` or `--no-brain`): no owner proof (S7b).
pub const BRAIN_NOT_VERIFIED: &str = "Not verified: Heffy did not start this program, so it cannot check whose it is. Your screen, voice and typed text go to whatever program answers on this port.";
pub const ACT_QUIET: Duration = Duration::from_secs(10);
/// A command or an insert that never says it is done stops counting after
/// this long, so a lost reply cannot lock the settings for good.
pub const ACT_STUCK: Duration = Duration::from_secs(120);

/// `at` was less than `span` before `now`.
pub fn within(at: Option<Instant>, now: Instant, span: Duration) -> bool {
    at.is_some_and(|t| now.saturating_duration_since(t) < span)
}
const MAX_NOTICES: usize = 5;
/// A reply about to be spoken: wake word listening pauses this long even
/// before the voice starts (its first sentence is still being made).
const SAY_MUTE: Duration = Duration::from_millis(1500);
/// After Heffy's voice ends, the wake stream stays muted this much longer
/// (the room's echo; S21).
const SAY_TAIL: Duration = Duration::from_millis(400);
/// How long the brain has to answer wake.start before the app gives up
/// listening for the name (S20). Loading the detector takes a few seconds,
/// and half a minute on a computer that is busy starting everything else:
/// giving up there would leave Heffy deaf until its next start.
const WAKE_ANSWER_WAIT: Duration = Duration::from_secs(120);
/// A request after the name with no wake.ended this long after the name
/// ends as heard nothing (GLM W5): the brain waits 6 s for speech and cuts a
/// request at 30 s, so only a brain that lost it (an older one swapping its
/// detector mid-request) or hangs gets here. B4: after a filler ("Okay.")
/// the brain opens the recording again, so an episode can take longer.
const WAKE_HEARD_MAX: Duration = Duration::from_secs(90);
/// The longest request after the name the brain records (wake_listen.py MAX_REQUEST_S).
const WAKE_REQUEST_S: u32 = 30;

/// "OpenAI (gpt-4o-mini-transcribe)" for `openai:gpt-4o-mini-transcribe` (S22).
fn stt_company(stt: &str) -> String {
    let (vendor, model) = stt.trim().split_once(':').unwrap_or((stt.trim(), ""));
    let who = match vendor {
        "openai" => "OpenAI",
        "gemini" | "google" => "Google",
        "openrouter" => "OpenRouter",
        "groq" => "Groq",
        "deepgram" => "Deepgram",
        "assemblyai" => "AssemblyAI",
        "openai-compatible" => "the server set in Settings",
        "custom-stt" => "your own speech server",
        "fake" => return "the test transcriber (it keeps nothing)".into(),
        "" => "the speech service",
        v => v,
    };
    if model.is_empty() {
        who.to_string()
    } else {
        format!("{who} ({model})")
    }
}

/// [`stt_company`], with your own speech server's address (S22: the person
/// knows where the voice goes).
fn stt_who(s: &Settings) -> String {
    if crate::brainhost::is_custom_stt(&s.stt) {
        let host = s
            .stt_base_url
            .trim()
            .split("://")
            .nth(1)
            .and_then(|r| r.split(['/', '?', '#']).next())
            .unwrap_or("");
        if !host.is_empty() {
            return format!("your own speech server at {host}");
        }
    }
    stt_company(&s.stt)
}

/// Settings, when the connected brain cannot listen for a name (S20).
const WAKE_UNSUPPORTED: &str = "The connected brain does not listen for a name (it is older than this app, or was started by hand). The microphone stays closed.";
/// No "yes" counts this soon after a confirmation appears, in the panel or
/// on the pill (`overlay::model::ANSWER_AFTER`: the fade-in, then a full
/// second): a click already on its way cannot answer, and the person has
/// time to read the question.
/// How often a running app prunes History and memory to their retention.
const PRUNE_EVERY: Duration = Duration::from_secs(3600);
pub(crate) const CONFIRM_SETTLE: Duration =
    Duration::from_millis((crate::overlay::model::ANSWER_AFTER * 1000.0) as u64);
/// The longest confirmation summary the panel shows (S14b).
pub const MAX_CONFIRM_CHARS: usize = 4000;

/// A confirmation summary as the person sees it, on the pill and in the
/// panel (S14b): no control or format characters, whitespace runs as one
/// space; past `MAX_CONFIRM_CHARS` its head and its tail, with how much is
/// left out in between, so the end of a long `type` is never hidden.
pub fn confirm_summary(raw: &str) -> String {
    let clean = heffy_client_core::safety::shown_text(raw);
    let n = clean.chars().count();
    if n <= MAX_CONFIRM_CHARS {
        return clean;
    }
    let keep = (MAX_CONFIRM_CHARS - 60) / 2;
    let head: String = clean.chars().take(keep).collect();
    let tail: String = clean.chars().skip(n - keep).collect();
    format!(
        "{head} \u{2026} [{} characters not shown] \u{2026} {tail}",
        n - 2 * keep
    )
}

/// `draw`: shapes, ink and the answer card; `draw.visible`: the drawings are
/// in the frames the model sees (protocol `x-draw`).
pub const CAP_DRAW: &str = "draw";
pub const CAP_DRAW_VISIBLE: &str = "draw.visible";
/// The History page shows `recent` in full; the panel the first three.
const RECENT: usize = crate::history::CAP;
/// B2: while a voice question listens in silence, report coverage often
/// enough that the answer audio ending after the last report is confirmed.
pub(super) const VOICE_REPORT_EVERY: Duration = Duration::from_millis(200);
/// B2: never keep one cumulative silent verdict longer than the meter history
/// is comfortable certifying; a fresh 500 ms window starts after this.
const VOICE_COVER_MAX: Duration = Duration::from_secs(20);
const SHORT: usize = 40;

/// What the windows must do. The real loop applies these to the shell and
/// the overlay; `--headless-test` prints them.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Render(Box<AppView>),
    Overlay(OverlayCmd),
    ShowPanel,
    HidePanel,
    ShowSettings,
    ShowHistory,
    ShowOnboarding,
    /// The onboarding window on the model step alone ("Connect a brain").
    ShowConnect,
    SetShortcuts {
        talk: Shortcut,
        open: Shortcut,
    },
    /// "Open Heffy when I sign in": set or remove the Run value.
    LaunchAtLogin(bool),
    Notify {
        title: String,
        body: String,
    },
    Quit,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Conn {
    /// Nothing tried yet (or quit).
    Off,
    /// Waiting for the brain worker.
    Starting,
    /// The session thread runs and connects.
    Connecting,
    Connected,
    /// The brain is missing, foreign or failed; or the session was refused.
    Failed(String),
}

/// The confirmation the brain waits for.
#[derive(Clone, Debug)]
struct Pending {
    id: String,
    summary: String,
    shown: Instant,
    deadline: Instant,
    /// A request heard after the wake word, not a command (S17).
    wake: bool,
    /// B2: the brain allows a spoken yes/no for this question and this client
    /// is listening for it (wake stream open, voice on, not Live). False:
    /// click only, as for the most dangerous confirmations.
    voice: bool,
    /// The last `confirm.voice` sent for this question (ready, real level).
    voice_sent: Option<(bool, Sound)>,
    /// Continuous silence coverage start for the current ready spell, and
    /// when the last report went out (periodic reports keep coverage current
    /// through audio that ends long after the first report).
    voice_from: Option<Instant>,
    voice_sent_at: Option<Instant>,
    /// The whole text the summary clipped, as shown (N4).
    detail: Option<String>,
}

/// The speech-model worker's state, as the UI thread knows it.
#[derive(Clone, Debug, Default)]
struct Models {
    /// The model being downloaded.
    installing: Option<String>,
    removing: Option<String>,
    /// "Keep it on this PC": a plan request is out.
    on_this_pc_plan: bool,
    /// Removed once the brain no longer uses it (after its restart).
    remove_after_brain: Option<String>,
    /// The model on this PC is being repaired: the brain that held its
    /// files is stopped and starts again when the repair ends.
    repairing: bool,
    /// The speech model of a repair that waits for the brain to let go of
    /// the files: the download starts when the brain says it has stopped.
    repair_install: Option<String>,
    status_running: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Timer {
    Reconnect,
    Insert(String),
    BrainCheck,
}

pub struct Controller {
    ports: Ports,
    /// The file's settings while Heffy asks whether to keep them (U3-2):
    /// until then it runs with the safer values and keeps the file's own.
    settings_ask: Option<(Settings, crate::seal::Why)>,
    /// A settings document is from a newer schema version: both documents
    /// are used read-only for this session and never rewritten or repaired.
    settings_read_only: bool,
    opts: Options,
    settings: Settings,
    history: History,
    /// The exactly-once ledger of task actions (issue #11), shared with the
    /// session thread's hook and kept across sessions.
    ledger: Arc<Mutex<super::ledger::Ledger>>,
    memory: Memory,
    /// Routines of instant commands the person saved by typing in the panel.
    routines: Routines,
    /// The last instant commands of this run (what "save last N" saves).
    recent_local: Recent,
    /// Tasks already counted in `recent_local`.
    recent_ids: HashSet<String>,
    /// What this panel itself sent: typed requests not answered yet, and push
    /// to talk releases not matched to a task yet. Only a task one of these
    /// started may become a step of a routine (`claimed`).
    asked: std::collections::VecDeque<String>,
    /// When each push to talk was released: one expires after `VOICE_CLAIM`.
    voice_asks: Vec<Instant>,
    /// Task -> what this panel sent for it (decided when it is first seen).
    claimed: HashMap<String, Claim>,
    actions: Receiver<UiAction>,
    internal_rx: Receiver<Internal>,
    internal_tx: Sender<Internal>,
    wake: Wake,
    effects: Vec<Effect>,
    view: AppView,
    rendered: Option<AppView>,

    generation: u64,
    conn: Conn,
    session: Option<Box<dyn SessionPort>>,
    /// Bumped whenever `session` is replaced.
    session_serial: u64,
    session_id: Option<String>,
    session_mode: String,
    brain_owned: bool,
    /// The session URL of the brain this app started, this run (its port
    /// may differ from `brain_url`), and why it moved there.
    brain_at: Option<String>,
    brain_moved: Option<String>,
    /// Why the last start or session ended without a brain (for the panel's
    /// reason and the talk key's answer); None while one runs or starts.
    no_brain: Option<NoBrain>,
    /// The Dry-run task on screen (`view.dry_run`) was the person's own,
    /// typed or said with the talk key, not heard after the wake word: its
    /// rerun is theirs too. A wake request reruns as a replay, which the
    /// brain checks at least as strictly.
    dry_run_user: bool,
    /// Tasks that sent an `open` line (so "Do it for real" with no app
    /// picked opens it in the launch step).
    open_tasks: HashSet<String>,
    background_requested: bool,
    /// The request came from the person's own click on the hint (the OK Drive
    /// needs), not from speech.
    background_by_click: bool,
    /// What the launch step opened, by task, until the task ends.
    launches: HashMap<String, (OpenKind, String, Option<String>)>,
    /// The app "Work in" picks: (task, program file name), with the
    /// `view.opened` line that offers it. Never taken from the page.
    work_in: Option<(String, String)>,
    /// The talk key is still held after its utterance ended with the
    /// connection (`end_waiting`): its release still closes the utterance in
    /// the driver, which otherwise keeps treating the next one as the lost
    /// one's tail (`Talk::Interrupted`). The driver answers with its
    /// `offline` error, which the screen shows.
    talk_cut: bool,
    brain_failures: u32,
    pending: Vec<Inbound>,
    /// A typed request refused because Heffy could not think, kept and sent
    /// once the connection comes back (the card says it is saved).
    saved_ask: Option<String>,
    route: SharedRoute,
    mic_gen: u64,
    listening: bool,
    // 026-B5 start
    /// Follow-up listening after the model asked a question back.
    followup: Option<FollowUp>,
    /// How long follow-up listening waits for the answer (shorter in tests).
    followup_wait: Duration,
    /// How much quiet after speech ends the follow-up answer (shorter in tests).
    followup_silence: Duration,
    /// The session the current follow-up answer window belongs to.
    followup_serial: u64,
    /// Counter for unique follow-up recording ids.
    followup_rec_seq: u64,
    // 026-B5 end
    live_on: bool,
    wants_live: bool,
    stopped: bool,
    voice_local_brain: bool,
    /// The brain said in session.created that it listens for a name (S20).
    brain_wake: bool,
    /// ... and that it can test the name (`wake_test`): only a brain Heffy
    /// started gets `wake.test.start` (S20).
    brain_wake_test: bool,
    /// "Test the name", as the controller drives it.
    wake_test: WakeTest,
    /// How long after the test's own seconds it ends by itself if the
    /// brain says nothing (shorter in tests).
    wake_test_margin: Duration,
    /// How long the brain has to answer wake.start (S20; shorter in tests).
    wake_answer_wait: Duration,
    /// How long a request after the name may go without wake.ended (GLM W5).
    wake_heard_max: Duration,
    /// Windows is locked, disconnected or on the secure desktop (S21).
    desk_away: bool,
    /// The wake word may listen and fetch its model (TASK-VOICE 1): set
    /// when onboarding is done (at start, or by its end), by the voice
    /// step's Continue with the wake word checked, or by turning it on in
    /// Settings. A new install's wake word is on from the first start, but
    /// nothing listens before the person has seen the voice step's box.
    wake_armed: bool,
    timers: Vec<(Instant, Timer)>,
    last_state: Instant,
    /// History and memory are pruned to their retention hourly too, not
    /// only at start (U3-15).
    last_prune: Instant,

    tasks: HashMap<String, TaskRec>,
    active_task: Option<String>,
    /// The command line and whether it requested a direct launch.
    cmd_lines: HashMap<String, (String, bool)>,
    /// Commands sent to the screen and not yet done, by when they came.
    in_flight: HashMap<String, Instant>,
    /// The last command that came outside a task and outside an insert.
    act_seen: Option<Instant>,
    remembered: HashSet<String>,
    replays: Vec<String>,
    insert_pending: Option<Instant>,
    /// The panel's notice while frames are held (S8).
    held_notice: Option<String>,
    /// The notice that explains the mode of the running session (chosen in
    /// `connect`, why it is not the one picked) and the mode it belongs to:
    /// replaced or cleared when that mode changes, so a notice for another
    /// mode never stays on screen.
    mode_notice: Option<(Mode, String)>,
    /// The effective mode decided in `connect` before the brain session
    /// starts, and why it is not the mode picked. `open_session` opens the
    /// session in exactly this mode; none while no connection is being set up.
    chosen_mode: Option<(Mode, Option<String>)>,
    trace: Vec<String>,
    quit: bool,
    confirm: Option<Pending>,
    models: Models,
    wake_word: WakeWord,
    /// The model step: a key typed for a check that runs, by target, kept
    /// only until its result (saved when it passed), and a custom
    /// endpoint's name.
    connect_typed: HashMap<String, crate::contracts::Secret>,
    connect_names: HashMap<String, String>,
    /// Built-in updates (`updates.rs`).
    upd: updates::Updates,
}

#[path = "diag.rs"]
mod diag;
#[path = "model_step.rs"]
mod model_step;

#[path = "on_this_pc.rs"]
mod on_this_pc;
#[path = "updates.rs"]
mod updates;

/// Wake word listening, as the controller drives it.
#[derive(Clone, Debug, Default)]
struct WakeWord {
    /// The microphone is open for the brain's detector: opened only once
    /// the brain answered wake.start with wake.state {on: true} (S20).
    mic: bool,
    /// wake.start was sent and the brain's answer is awaited since then;
    /// the microphone stays closed meanwhile (S20).
    asked: Option<Instant>,
    /// The name was heard; the request after it is being said.
    heard: bool,
    heard_follow: bool,
    talk: Option<TalkOpen>,
    talk_closed_until: Option<Instant>,
    /// (name, sensitivity, idle seconds) sent with wake.start.
    sent: Option<(String, String, u32)>,
    /// The brain (or the microphone) refused these settings: not
    /// asked again until it changes, the model arrives or the brain reconnects.
    refused: Option<(String, String, u32)>,
    /// A reply is about to play until then: no listening for the name.
    mute_until: Option<Instant>,
    /// Heffy's voice was on at the last pass: its end starts the tail (S21).
    was_speaking: bool,
    /// The model was fetched once by itself this run (wake turned on without it).
    auto_installed: bool,
    /// When the name was heard (wake.detected): the sound report looks back from here (S17).
    heard_at: Option<Instant>,
    /// Spans the stream was muted for Heffy's own voice: the detector heard
    /// nothing then, so the output meter does not count there (S17).
    muted: Vec<(Instant, Option<Instant>)>,
    /// The sound reported with the last request heard (S17).
    last_sound: Option<Sound>,
    /// Spoken stops heard lately (S17: the panel counts them).
    stops: Vec<Instant>,
    /// What refused it last, in the header's words ("detector failed").
    fail: Option<&'static str>,
}

#[derive(Clone, Debug)]
struct TalkOpen {
    until: Instant,
    idle_s: u32,
    russian: bool,
}

/// "Test the name" (Settings > Voice): the microphone opens only on the
/// brain's `wake.test.state {on: true}` for the name asked (S20) and closes on
/// any end; listening for the name waits meanwhile and comes back after.
#[derive(Clone, Debug, Default)]
struct WakeTest {
    /// wake.test.start was sent and the brain's answer is awaited since then.
    asked: Option<Instant>,
    /// The name it was sent with.
    word: Option<String>,
    /// The microphone is open for the test.
    mic: bool,
    /// When the test's own seconds are over (the countdown).
    until: Option<Instant>,
}

impl WakeTest {
    fn running(&self) -> bool {
        self.asked.is_some() || self.mic
    }
}

/// The brain answers a test within its seconds plus its own 5 s wait for the
/// microphone; past this margin on top, the app ends the test by itself.
const WAKE_TEST_MARGIN: Duration = Duration::from_secs(6);
/// The longest test the app keeps the microphone open for, whatever the
/// brain says.
const WAKE_TEST_MAX_S: f64 = 30.0;
const WAKE_TEST_LOST: &str = "The connection to the brain was lost, so the test stopped.";
const WAKE_TEST_NO_ANSWER: &str = "The brain did not start the test in time.";
const WAKE_TEST_NO_RESULT: &str = "The brain did not say in time whether it heard the name.";
/// Said when the talk key or Live is pressed during the test.
const WAKE_TEST_BUSY: &str = "Heffy is testing its name. Wait for the result or press Cancel.";

/// Spoken stops are counted over this long (S17).
const WAKE_STOPS_SPAN: Duration = Duration::from_secs(600);
/// A push to talk that no task of the brain answered stops counting after this.
const VOICE_CLAIM: Duration = Duration::from_secs(30);
// 026-B5 start: follow-up listening after a question back from the model.
/// How long Heffy listens for the answer after a question back, without the
/// wake word (~8 seconds).
const FOLLOWUP_WAIT: Duration = Duration::from_secs(8);
/// After the person spoke in the follow-up, this much quiet ends the answer.
const FOLLOWUP_SILENCE: Duration = Duration::from_millis(1100);
/// Microphone level (0..1) that counts as the person speaking the answer.
const FOLLOWUP_LEVEL: f32 = 0.06;

/// Follow-up listening: Heffy asked the person a question back; the
/// microphone stays open for the answer without the wake word, and the
/// recorded answer continues the same task (origin follow_up, bound to one
/// task, one question and one recording). The client never infers a question
/// from punctuation: the brain tags the say in the protocol.
#[derive(Clone, Debug)]
struct FollowUp {
    /// When listening gives up: the question finished speaking, or waiting
    /// for Heffy's own voice to finish before the microphone opens.
    until: Instant,
    /// The microphone is open for the answer (`self.listening` is true).
    mic: bool,
    /// The person started speaking the answer, and when they were last loud.
    heard: bool,
    last_loud: Instant,
    /// The session this answer window belongs to (the close signal goes
    /// nowhere else).
    serial: u64,
    /// What the question say named: the task, the question and this one
    /// recording. Sent with every follow-up audio chunk and its end/cancel.
    task_id: i64,
    question_id: String,
    recording_id: String,
}

/// What the microphone is recording for: push to talk, wake words, or one
/// follow-up answer with its own origin and binding.
#[derive(Clone, Debug)]
enum MicMode {
    Talk,
    Wake,
    FollowUp {
        task_id: i64,
        question_id: String,
        recording_id: String,
    },
}

/// Follow-up answers are heard in acting modes only: the brain opens its
/// answer window there and treats the recording as origin follow_up. In
/// dry-run or Guide nothing acts, so nothing listens (026-B5).
fn followup_mode_ok(mode: &str) -> bool {
    mode == "drive" || mode == "background"
}
// 026-B5 end

/// What this panel sent for a task the brain says the person started.
#[derive(Clone, Debug, PartialEq)]
enum Claim {
    No,
    /// A typed request: this exact text.
    Typed(String),
    /// A push to talk: the panel does not know the words, the brain does.
    Voice,
}

fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Brain text kept in the view at most this long (U3-15): a notice, the
/// status label, a transcript, a disconnect reason. The view is posted to
/// the panel on every change, so an unbounded string from a peer would
/// freeze it (S15).
const MAX_NOTICE_CHARS: usize = 500;
const MAX_LABEL_CHARS: usize = 60;
const MAX_TRANSCRIPT_CHARS: usize = 1000;
const MAX_REASON_CHARS: usize = 200;

/// `text` cut to `max` characters with an ellipsis.
fn cap(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max - 1).collect();
    format!("{cut}\u{2026}")
}

/// "Heffy has no key" -> "heffy has no key" is wrong for names, so only
/// a leading article or pronoun word is lowered; anything else stays.
fn lower_first(text: &str) -> String {
    let t = text.trim();
    let first = t.split_whitespace().next().unwrap_or("");
    if [
        "The", "A", "An", "No", "It", "This", "That", "There", "Another", "Your", "Port", "Process",
    ]
    .contains(&first)
    {
        let mut c = t.chars();
        c.next()
            .map(|f| f.to_lowercase().collect::<String>() + c.as_str())
            .unwrap_or_default()
    } else {
        t.to_string()
    }
}

fn short(text: &str) -> String {
    let t = text.trim();
    if t.chars().count() <= SHORT {
        return t.to_string();
    }
    let cut: String = t.chars().take(SHORT - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// The mode a session gets and, when it is not the one picked, why. Picking
/// Drive is the OK: it is never turned into Dry run for a missing consent
/// flag. Background acts on one app, so it needs Private mode with an app
/// (the CLI's rules, `runner::parse_args`).
pub fn effective_mode(s: &Settings) -> (Mode, Option<String>) {
    match Mode::parse(s.mode.trim()) {
        Some(Mode::Background) if private_app(s).is_none() => (
            Mode::DryRun,
            Some(
                "Background works inside one app you pick in Settings (Private mode). Until then Heffy opens the apps, \
                 folders and links you ask for and only shows the other steps."
                    .into(),
            ),
        ),
        Some(m) => (m, None),
        None => (
            Mode::DryRun,
            Some(format!("Unknown mode {:?}: Heffy runs in Dry run.", s.mode)),
        ),
    }
}

fn russian_request(settings: &Settings, title: &str) -> bool {
    settings.voice_language.split(['-', '_']).next() == Some("ru")
        || title.chars().any(|c| matches!(c, 'А'..='я' | 'Ё' | 'ё'))
}

/// The app Private mode shares, when Private mode is on.
pub fn private_app(s: &Settings) -> Option<String> {
    if s.capture_mode.trim() != "private" {
        return None;
    }
    s.private_app
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_string)
}

/// Settings whose change needs a fresh session (and maybe a new brain).
fn session_relevant(a: &Settings, b: &Settings) -> bool {
    a.provider != b.provider
        || a.provider_base_url != b.provider_base_url
        || a.decider != b.decider
        || a.brain_url != b.brain_url
        || a.auto_start_brain != b.auto_start_brain
        || a.mode != b.mode
        || a.capture_mode != b.capture_mode
        || a.private_app != b.private_app
        || a.drive_consent != b.drive_consent
        || a.confirm_risky != b.confirm_risky
        || a.countdown != b.countdown
        || a.live_provider != b.live_provider
        || a.voice_local != b.voice_local
        || a.voice_language != b.voice_language
        || a.speech_model != b.speech_model
        || a.stt != b.stt
        || a.stt_base_url != b.stt_base_url
        // The capabilities in session.create.
        || a.drawing_on != b.drawing_on
        || a.see_heffy != b.see_heffy
}

/// What a settings change would weaken, when it does: confirmations off,
/// Drive allowed or picked, another model, decider or brain, a brain the app
/// does not start, the model seeing Heffy, more of the screen shared,
/// another speech recognizer or speech model, or memory turned on.
/// Refused while the agent acts or Live is on ([`Controller::busy`]).
pub fn weakens_safety(old: &Settings, new: &Settings) -> Option<&'static str> {
    let private = |s: &Settings| s.capture_mode.trim() == "private";
    if old.confirm_risky && !new.confirm_risky {
        Some("\u{201C}Ask before risky actions\u{201D}")
    } else if !old.drive_consent && new.drive_consent || old.mode.trim() != "drive" && new.mode.trim() == "drive" {
        Some("Drive mode")
    } else if old.provider != new.provider
        || old.provider_base_url != new.provider_base_url
        || old.decider != new.decider
        || old.live_provider != new.live_provider
    {
        Some("the model")
    } else if old.brain_url != new.brain_url || old.auto_start_brain != new.auto_start_brain {
        Some("the brain")
    } else if !old.see_heffy && new.see_heffy {
        Some("what the model sees")
    } else if private(old) && (!private(new) || old.private_app != new.private_app) {
        Some("what Heffy shares")
    } else if !old.disclosure_accepted && new.disclosure_accepted {
        Some("screen sharing")
    } else if old.stt != new.stt
        || old.stt_base_url != new.stt_base_url
        || old.voice_local != new.voice_local
        || old.speech_model != new.speech_model
    {
        Some("speech recognition")
    } else if !old.memory_enabled && new.memory_enabled {
        Some("memory")
    } else if old.launch_at_login != new.launch_at_login {
        Some("opening Heffy at sign-in")
    } else if old.countdown != new.countdown {
        Some("the confirmation countdown")
    } else if (new.voice_on && new.voice_engine != "system") && (old.voice_engine != new.voice_engine || !old.voice_on)
    {
        Some("where spoken replies go")
    } else if old.show_buddy && !new.show_buddy {
        Some("the companion")
    } else if !old.drawing_on && new.drawing_on {
        Some("drawings")
    } else if old.microphone_id != new.microphone_id
        || old.talk_shortcut != new.talk_shortcut
        || old.open_shortcut != new.open_shortcut
    {
        Some("the microphone and its shortcuts")
    } else if !old.crash_reports && new.crash_reports {
        Some("crash reports")
    } else if wake_weaker(old, new) {
        Some("the wake word")
    } else {
        None
    }
}

/// S18: the wake word turned on, another name, or a higher sensitivity: the
/// microphone listens for more, so it waits like the other safety settings.
/// The chime turned off too: it is the sound that tells the person the
/// microphone now records a request, as the companion is the sign that the
/// agent acts.
fn wake_weaker(old: &Settings, new: &Settings) -> bool {
    let rank = |s: &Settings| match WakeSensitivity::parse(s.wake_sensitivity.trim()) {
        Some(WakeSensitivity::Low) => 0,
        Some(WakeSensitivity::High) => 2,
        _ => 1,
    };
    (!old.wake_on && new.wake_on)
        || old.wake_word.trim() != new.wake_word.trim()
        || rank(new) > rank(old)
        || (old.wake_chime && !new.wake_chime)
}

/// The app's capabilities beyond core's: Live, the brain's voice, and
/// drawing when it is on (its drawings in the frames only when the user lets
/// the model see Heffy and the whole screen is shared, as macOS).
pub fn capabilities(s: &Settings) -> Vec<String> {
    let mut c = vec![CAP_LIVE.to_string(), CAP_VOICE_OUT.to_string()];
    if s.drawing_on {
        c.push(CAP_DRAW.into());
        if s.see_heffy && private_app(s).is_none() {
            c.push(CAP_DRAW_VISIBLE.into());
        }
    }
    // Always offered: turning the wake word on or off needs no new session.
    c.push(CAP_WAKE.into());
    c
}

/// The wake word model as Settings lists it.
fn initial_wake() -> WakeView {
    WakeView {
        model: SpeechModelView {
            spec: WAKE_MODEL.into(),
            name: "Wake word".into(),
            note: "Hears the name on this computer. English and Russian.".into(),
            size_mb: Some(super::speech::WAKE_SIZE_MB),
            checking: true,
            ..SpeechModelView::default()
        },
        ..WakeView::default()
    }
}

/// The catalog with nothing known yet.
fn initial_models() -> Vec<SpeechModelView> {
    super::speech::CATALOG
        .iter()
        .map(|m| SpeechModelView {
            spec: m.spec.into(),
            name: m.name.into(),
            note: m.note.into(),
            size_mb: Some(m.size_mb),
            checking: true,
            languages: m.languages.into(),
            speed: m.speed.into(),
            best_for: m.best_for.iter().map(|c| c.to_string()).collect(),
            ..SpeechModelView::default()
        })
        .collect()
}

impl Controller {
    pub fn new(
        opts: Options,
        ports: Ports,
        actions: Receiver<UiAction>,
        wake: Wake,
        (internal_tx, internal_rx): (Sender<Internal>, Receiver<Internal>),
    ) -> Controller {
        // S14c, U3-2: the safety fields' own copy is in Credential Manager;
        // without a readable one Heffy runs safer and asks. The schema
        // version check, the migration chain, the installer's sign-in
        // choice and the stale-file repair are one start-up decision
        // (`settings_migrate::boot`), made before the controller reads the
        // settings.
        let mut ports = ports;
        let stored = ports.keys.safety_read();
        let protected_copy_read =
            matches!(&stored, crate::seal::Stored::Found(json) if crate::seal::decode_copy(json).is_ok());
        let boot =
            crate::settings_migrate::boot(&ports.data_dir, stored, &mut |s: &Settings| ports.keys.safety_write(s));
        let mut settings = boot.settings;
        // 026-L8-crash-client: crash reports start on only when the protected
        // copy says on AND a previous successful opt-in left its unsealed
        // `crash-reports.optin` file AND no revocation marker exists. A
        // revoked or never-opted-in profile shows off and stays off.
        if !crate::crash_report::startup_allowed(&ports.data_dir, settings.crash_reports) {
            settings.crash_reports = false;
        }
        // The sender reads only the in-process switch and the in-memory
        // "Keep it on this PC" choice the UI shows, never a saved provider.
        crate::crash_report::set_offline(super::offline::on_this_pc(&settings.provider));
        crate::crash_report::start(&ports.local_dir, &ports.data_dir, settings.crash_reports);
        let settings_ask = boot.ask;
        let seal_notice = boot.notice;
        let settings_read_only = boot.read_only;
        // 026-B2: a profile whose setup never finished sits on the old
        // Background default and would open its first session in a mode
        // nobody picked (the stale Dry-run with a Background/Private
        // notice). Decide Drive before the first session starts, from the
        // sealed copy only: setup genuinely unfinished (no disclosure in
        // the protected copy, no app, no consent). The unsealed
        // `start_mode_chosen` flag in the settings file is never read, so
        // editing that file cannot change the protected mode. A profile
        // that finished setup and any mode the person chose are left
        // alone. Drive still waits for setup's one OK (`drive_consent`).
        if !settings_read_only
            && settings_ask.is_none()
            && protected_copy_read
            && !settings.disclosure_accepted
            && settings.mode == "background"
            && private_app(&settings).is_none()
            && !settings.drive_consent
        {
            let mut moved = settings.clone();
            moved.mode = "drive".into();
            match ports.keys.safety_write(&moved) {
                Ok(()) => {
                    log("settings: setup never finished: the mode moves to Drive, the OK still comes from setup");
                    settings = moved;
                    if ports.data_dir.join(crate::settings::FILE).exists()
                        && let Err(e) = crate::settings::save_to(&ports.data_dir, &settings)
                    {
                        log(&format!("settings: {e}"));
                    }
                }
                Err(e) => log(&format!(
                    "settings: the protected copy was not written: {}",
                    applog::kind(&e)
                )),
            }
        }
        // 0.2.6: picking Drive is the OK. A profile whose sealed mode is
        // Drive but whose consent flag is off (0.2.5 -> 0.2.6) gets the
        // consent now, so no session starts in Dry run for it.
        if !settings_read_only
            && settings_ask.is_none()
            && protected_copy_read
            && let Some(moved) = crate::seal::drive_means_consent(&settings)
        {
            match ports.keys.safety_write(&moved) {
                Ok(()) => {
                    log("settings: Drive picked, Drive allowed");
                    settings = moved;
                    if ports.data_dir.join(crate::settings::FILE).exists()
                        && let Err(e) = crate::settings::save_to(&ports.data_dir, &settings)
                    {
                        log(&format!("settings: {e}"));
                    }
                }
                Err(e) => log(&format!(
                    "settings: the protected copy was not written: {}",
                    applog::kind(&e)
                )),
            }
        }
        // S10: history and memory stay on this PC; an older version kept
        // them in the roaming profile.
        crate::history::move_to_local(&ports.data_dir, &ports.local_dir);
        let mut history = History::load_from(&ports.local_dir);
        // Pruned, or scrubbed on load (an older version's typed text): on
        // disk now, not at the next task (U3-15).
        history.prune(now_unix());
        let _ = history.flush();
        let memory = Memory::load(&ports.local_dir);
        // Issue #11: steps the app left running when it last quit become
        // `Uncertain` here, before any session runs again.
        let ledger_file = ports.local_dir.join(super::ledger::FILE);
        let ledger = Arc::new(Mutex::new(super::ledger::Ledger::load_at(ledger_file)));
        let routines = Routines::load(&ports.local_dir);
        let mut view = AppView {
            settings: settings.clone(),
            mode: settings.mode.clone(),
            version: env!("CARGO_PKG_VERSION").into(),
            keys: ports.keys.status(),
            microphones: (ports.microphones)(),
            speech_models: initial_models(),
            wake: initial_wake(),
            on_this_pc: crate::contracts::OnThisPcView {
                state: "checking".into(),
                vision_name: super::offline::VISION_NAME.into(),
                active: super::offline::on_this_pc(&settings.provider),
                ..Default::default()
            },
            ..AppView::default()
        };
        view.brain = BrainView {
            state: BrainState::Stopped,
            detail: None,
        };
        view.notices.extend(seal_notice);
        if memory.untrusted {
            log("memory: the file was not written by Heffy; memory starts empty");
            view.notices.push("Heffy's memory file was not written by this Heffy (changed outside it, or kept by an older version), so memory starts empty.".into());
        }
        if routines.untrusted {
            log("routines: the file was not written by Heffy; no routines");
            view.notices.push(
                "Heffy's routines file was not written by this Heffy, so your saved routines start empty.".into(),
            );
        }
        let mut ctl = Controller {
            settings_ask,
            settings_read_only,
            ports,
            opts,
            settings,
            history,
            ledger,
            memory,
            routines,
            recent_local: Recent::default(),
            recent_ids: HashSet::new(),
            asked: Default::default(),
            voice_asks: Vec::new(),
            claimed: HashMap::new(),
            actions,
            internal_rx,
            internal_tx,
            wake,
            effects: Vec::new(),
            view,
            rendered: None,
            generation: 0,
            conn: Conn::Off,
            session: None,
            session_serial: 0,
            session_id: None,
            session_mode: "dry-run".into(),
            brain_owned: false,
            brain_at: None,
            brain_moved: None,
            no_brain: None,
            dry_run_user: false,
            open_tasks: HashSet::new(),
            background_requested: false,
            background_by_click: false,
            launches: HashMap::new(),
            work_in: None,
            talk_cut: false,
            brain_failures: 0,
            pending: Vec::new(),
            saved_ask: None,
            route: Arc::new(Mutex::new(Route::default())),
            mic_gen: 0,
            listening: false,
            // 026-B5 start
            followup: None,
            followup_wait: FOLLOWUP_WAIT,
            followup_silence: FOLLOWUP_SILENCE,
            followup_serial: 0,
            followup_rec_seq: 0,
            // 026-B5 end
            live_on: false,
            wants_live: false,
            stopped: false,
            voice_local_brain: false,
            brain_wake: false,
            brain_wake_test: false,
            wake_test: WakeTest::default(),
            wake_test_margin: WAKE_TEST_MARGIN,
            wake_answer_wait: WAKE_ANSWER_WAIT,
            wake_heard_max: WAKE_HEARD_MAX,
            desk_away: false,
            wake_armed: false,
            timers: Vec::new(),
            last_state: Instant::now(),
            last_prune: Instant::now(),
            tasks: HashMap::new(),
            active_task: None,
            cmd_lines: HashMap::new(),
            in_flight: HashMap::new(),
            act_seen: None,
            remembered: HashSet::new(),
            replays: Vec::new(),
            insert_pending: None,
            held_notice: None,
            mode_notice: None,
            chosen_mode: None,
            trace: Vec::new(),
            quit: false,
            confirm: None,
            models: Models::default(),
            wake_word: WakeWord::default(),
            connect_typed: HashMap::new(),
            connect_names: HashMap::new(),
            upd: updates::Updates::default(),
        };
        ctl.view.settings_ask = ctl.ask_view();
        ctl.refresh_custom_keys();
        ctl.wake_armed = ctl.settings.onboarded;
        ctl.view.wake.armed = ctl.wake_armed;
        ctl
    }

    /// The start-up question as the panel shows it.
    fn ask_view(&self) -> Option<crate::contracts::SettingsAsk> {
        let (file, why) = self.settings_ask.as_ref()?;
        Some(crate::contracts::SettingsAsk {
            reason: crate::seal::reason(why),
            changes: crate::seal::changes(file, &self.settings)
                .into_iter()
                .map(|c| (c.name.to_string(), c.file, c.now))
                .collect(),
        })
    }

    /// U3-2: the person's answer to "keep the values from your settings
    /// file?". Only a real click in the panel counts, never while the agent
    /// acts. Either way the answer is stored, and the question goes.
    fn settings_answer(&mut self, keep: bool, injected: bool) {
        if injected || self.settings_ask.is_none() {
            log("settings answer ignored");
            return;
        }
        if self.busy() {
            self.refuse("the safety settings");
            return;
        }
        let Some((file, _)) = self.settings_ask.take() else {
            return;
        };
        log(if keep {
            "settings: kept the file's values"
        } else {
            "settings: kept the safer values"
        });
        let mut chosen = if keep {
            crate::seal::Safety::of(&file).apply(&self.settings)
        } else {
            self.settings.clone()
        };
        // 026-L8-crash-client: crash-report opt-in is only ever set in setup
        // or Settings > Privacy (through the protected copy), never restored
        // from a file on this recovery answer.
        chosen.crash_reports = self.settings.crash_reports;
        self.save_settings(chosen);
        if self.settings.disclosure_accepted && self.conn == Conn::Off {
            self.connect();
        }
    }

    /// For worker threads that report to this controller.
    pub fn internal_sender(&self) -> Sender<Internal> {
        self.internal_tx.clone()
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }
    pub fn view(&self) -> &AppView {
        &self.view
    }
    #[cfg(test)]
    pub fn view_mut_for_test(&mut self) -> &mut AppView {
        &mut self.view
    }
    #[cfg(test)]
    pub fn mic_gen_for_test(&self) -> u64 {
        self.mic_gen
    }
    pub fn conn(&self) -> &Conn {
        &self.conn
    }
    /// The current session's number (draw lines carry it).
    pub fn session_serial(&self) -> u64 {
        self.session_serial
    }
    pub fn quitting(&self) -> bool {
        self.quit
    }
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }
    pub fn take_trace(&mut self) -> Vec<String> {
        std::mem::take(&mut self.trace)
    }
    /// A line for the panel from outside (a shortcut another program holds).
    pub fn add_notice(&mut self, text: String) {
        self.notice(text);
    }

    /// At launch: shortcuts, the companion, and the brain when the user has
    /// already agreed to share the screen.
    pub fn start(&mut self) {
        log(&format!("start: {CLIENT_NAME}, mode {}", self.settings.mode));
        self.effects.push(Effect::SetShortcuts {
            talk: self.settings.talk_shortcut,
            open: self.settings.open_shortcut,
        });
        self.effects.push(Effect::LaunchAtLogin(self.settings.launch_at_login));
        self.ports.speech.configure(&self.settings.clone());
        self.overlay(OverlayCmd::VisibleToCapture {
            visible: self.settings.see_heffy,
        });
        self.overlay(OverlayCmd::Show {
            visible: self.settings.show_buddy,
        });
        self.overlay(OverlayCmd::Companion {
            id: self.settings.companion.clone(),
        });
        self.overlay(OverlayCmd::Appearance {
            text_size: self.settings.text_size.clone(),
            font: self.settings.font.clone(),
        });
        self.rest_companion();
        if !self.settings.onboarded || !self.settings.disclosure_accepted {
            self.effects.push(Effect::ShowOnboarding);
        }
        if self.settings_ask.is_some() {
            self.effects.push(Effect::ShowPanel);
        }
        if self.settings.disclosure_accepted {
            self.connect();
        }
        self.check_models();
        self.updates_start();
        self.refresh_view();
    }

    /// One pass on the UI thread.
    /// Tests: how long the brain has to answer wake.start (S20).
    #[cfg(test)]
    pub fn set_wake_answer_wait(&mut self, wait: Duration) {
        self.wake_answer_wait = wait;
    }

    /// Tests: how long past its seconds a test ends by itself.
    #[cfg(test)]
    pub fn set_wake_test_margin(&mut self, margin: Duration) {
        self.wake_test_margin = margin;
    }

    /// Tests: how long a request after the name may go without wake.ended.
    #[cfg(test)]
    pub fn set_wake_heard_max(&mut self, max: Duration) {
        self.wake_heard_max = max;
    }

    // 026-B5 start
    /// Tests: how long follow-up listening waits for the answer.
    #[cfg(test)]
    pub fn set_followup_wait(&mut self, wait: Duration) {
        self.followup_wait = wait;
    }

    /// Tests: how much quiet after speech ends the follow-up answer.
    #[cfg(test)]
    pub fn set_followup_silence(&mut self, silence: Duration) {
        self.followup_silence = silence;
    }

    /// Tests: Heffy is waiting for the answer to a question back.
    #[cfg(test)]
    pub fn in_followup(&self) -> bool {
        self.followup.is_some()
    }
    // 026-B5 end

    pub fn tick(&mut self) {
        while let Ok(a) = self.actions.try_recv() {
            self.on_action(a);
        }
        while let Ok(m) = self.internal_rx.try_recv() {
            self.on_internal(m);
        }
        let serial = self.session_serial;
        let events = self.session.as_mut().map(|s| s.drain()).unwrap_or_default();
        for e in events {
            if self.session_serial != serial {
                break; // replaced mid-batch: the rest belongs to the old session
            }
            self.on_session(e);
        }
        self.run_timers();
        self.sync_wake_test();
        self.sync_followup(); // 026-B5
        self.sync_wake();
        self.sync_confirm_voice();
        if self.last_prune.elapsed() >= PRUNE_EVERY {
            self.last_prune = Instant::now();
            self.history.prune(now_unix());
            if self.memory.prune(now_unix()) {
                let _ = self.memory.save();
            }
        }
        self.history.save_due();
        self.updates_tick();
        if self.conn == Conn::Connected && self.last_state.elapsed() >= CLIENT_STATE_EVERY {
            self.last_state = Instant::now();
            if let Some(pointer) = (self.ports.cursor)() {
                self.send(Inbound::ClientState {
                    pointer,
                    frontmost: None,
                });
            }
        }
        self.refresh_view();
    }

    /// Ends everything (Quit, or the shell closing).
    pub fn shutdown(&mut self) {
        self.wake_off(false);
        self.cancel_followup("quit"); // 026-B5: the answer window closes too
        if self.listening || self.live_on {
            let _ = self.ports.mic.stop();
        }
        self.listening = false;
        self.live_on = false;
        self.ports.speech.stop();
        self.close_session();
        self.ports.brain.send(BrainReq::Stop);
        self.conn = Conn::Off;
        self.flush_history();
    }

    /// History on disk now (exit; tests).
    pub fn flush_history(&mut self) {
        if let Err(e) = self.history.flush() {
            log(&format!("history: {e}"));
        }
    }

    // ------------------------------------------------------------ helpers

    fn overlay(&mut self, cmd: OverlayCmd) {
        self.effects.push(Effect::Overlay(cmd));
    }

    fn rest_companion(&mut self) {
        self.overlay(OverlayCmd::Rest {
            follow: self.settings.follow_cursor,
        });
    }

    fn buddy(&mut self, mut state: BuddyState, text: Option<String>) {
        if state == BuddyState::Idle && self.wake_word.talk.is_some() {
            state = BuddyState::Listening;
        }
        if self.wake_word.talk_closed_until.is_some() {
            if state == BuddyState::Idle && text.is_none() {
                return;
            }
            self.wake_word.talk_closed_until = None;
        }
        self.view.buddy = state;
        self.overlay(OverlayCmd::State { state, text });
    }

    fn notice(&mut self, text: impl Into<String>) {
        let t = text.into();
        log(&format!("notice: {t}"));
        self.show_notice(t);
    }

    /// A notice whose text came from the brain or the model: shown, and
    /// logged by the caller as a code only (S7c).
    fn show_notice(&mut self, text: impl Into<String>) {
        let t = cap(&text.into(), MAX_NOTICE_CHARS);
        self.view.notices.retain(|n| *n != t);
        self.view.notices.push(t);
        let extra = self.view.notices.len().saturating_sub(MAX_NOTICES);
        self.view.notices.drain(..extra);
    }

    /// A notice that is true only for the mode the settings give now (why
    /// the session runs in another mode, or what the new mode does).
    fn set_mode_notice(&mut self, text: impl Into<String>) {
        let mode = effective_mode(&self.effective()).0;
        self.set_mode_notice_for(mode, text);
    }

    /// The same for the mode the session really runs in: replaces the last
    /// mode notice and is dropped as soon as the session is in another mode.
    fn set_mode_notice_for(&mut self, mode: Mode, text: impl Into<String>) {
        let raw = text.into();
        log(&format!("notice: {raw}"));
        self.clear_mode_notice();
        let t = cap(&raw, MAX_NOTICE_CHARS);
        self.show_notice(t.clone());
        self.mode_notice = Some((mode, t));
    }

    /// Drops the current mode's notice, if one is on screen.
    fn clear_mode_notice(&mut self) {
        if let Some((_, old)) = self.mode_notice.take() {
            self.view.notices.retain(|n| *n != old);
        }
    }

    /// Drops the mode notice when it belongs to a mode other than `mode`.
    fn clear_mode_notice_unless(&mut self, mode: Mode) {
        if self.mode_notice.as_ref().is_some_and(|(m, _)| *m != mode) {
            self.clear_mode_notice();
        }
    }

    fn show_error(&mut self, text: &str) {
        // 026-B1-messages: the pill says what the panel's notice table says.
        self.buddy(BuddyState::Error, Some(short(&person_text(text))));
    }

    fn trace(&mut self, line: String) {
        if self.opts.trace && self.trace.len() < 10_000 {
            self.trace.push(line);
        }
    }

    /// Effective settings: command-line overrides on top of the saved ones.
    fn effective(&self) -> Settings {
        let mut s = self.settings.clone();
        if let Some(url) = &self.opts.brain_url {
            s.brain_url = url.clone();
        }
        if self.opts.no_brain {
            s.auto_start_brain = false;
        }
        s
    }

    fn refresh_view(&mut self) {
        self.view.settings = self.settings.clone();
        self.view.on_this_pc.active = super::offline::on_this_pc(&self.settings.provider);
        crate::crash_report::set_offline(self.view.on_this_pc.active);
        let keys = &self.view.keys;
        self.view.speech_by_model =
            crate::brainhost::speech_by_model(&self.settings, |env| keys.iter().any(|k| k.env == env && k.set));
        self.view.settings_ask = self.ask_view();
        self.view.background_hint = self.background_hint();
        self.view.update = self.update_view();
        self.view.listening = self.listening;
        self.view.live_on = self.live_on;
        self.view.cant_think = self.cant_think();
        // "Do it for real" switches to Drive, which needs no app picked.
        self.view.wake.off = self.wake_off_reason();
        self.view.wake.talk_open = self.wake_word.talk.is_some();
        self.view.wake.talk_left_s = self.wake_word.talk.as_ref().map_or(0, |talk| {
            (talk
                .until
                .saturating_duration_since(Instant::now())
                .as_secs_f64()
                .ceil() as u32)
                .min(talk.idle_s)
        });
        self.view.wake_test.available = self.brain_wake_test && self.conn == Conn::Connected && self.session.is_some();
        self.view.mode = self.settings.mode.clone();
        self.view.recent = self.history.recent(RECENT);
        self.view.task = self
            .active_task
            .as_ref()
            .and_then(|id| self.tasks.get(id))
            .map(|t| TaskView {
                id: t.id.clone(),
                title: t.title.clone(),
                status: t.status.clone(),
                step: t.last_step(),
                started_at: t.started_at,
            });
        self.view.confirm = self.confirm.as_ref().map(|c| ConfirmView {
            id: c.id.clone(),
            summary: c.summary.clone(),
            seconds_left: c
                .deadline
                .saturating_duration_since(Instant::now())
                .as_secs_f64()
                .ceil(),
            voice: c.voice,
            detail: c.detail.clone(),
        });
        if self.rendered.as_ref() != Some(&self.view) {
            self.rendered = Some(self.view.clone());
            self.effects.push(Effect::Render(Box::new(self.view.clone())));
        }
    }

    fn send(&mut self, msg: Inbound) {
        if let Some(s) = &self.session {
            let _ = s.sender().send(msg);
        }
    }

    /// Sent now when connected, else when the session connects.
    fn send_or_queue(&mut self, msg: Inbound) {
        if self.conn == Conn::Connected && self.session.is_some() {
            self.send(msg);
        } else {
            self.pending.push(msg);
            if matches!(self.conn, Conn::Off | Conn::Failed(_)) {
                self.connect();
            }
        }
    }

    fn fail_pending(&mut self, why: &str) {
        let waiting = !self.pending.is_empty();
        if waiting {
            log(&format!("dropped {} waiting requests: {why}", self.pending.len()));
        }
        self.pending.clear();
        let short = self.cant_think().map_or_else(|| why.to_string(), |c| c.short);
        let live = self.live_on;
        if live {
            self.end_live(false);
        }
        if self.end_waiting(&short) || waiting || live {
            self.show_error(&short);
        }
        // stop_mic delivers its last chunk before returning. Discard it
        // together with any audio buffered before the connection failed.
        lock(&self.route).buffer.clear();
    }

    /// A request that was being said or waited for has no brain any more:
    /// the microphone the talk key opened closes, a request said after the
    /// name ends, and the screen stops saying Heffy listens or thinks. True
    /// when something was waiting (the caller shows why, `short`).
    fn end_waiting(&mut self, short: &str) -> bool {
        let mut waiting = self.followup.is_some(); // 026-B5: an answer window was waiting
        self.cancel_followup("waiting ended"); // 026-B5: the window closes, the audio is discarded
        if self.listening {
            self.stop_mic();
            self.listening = false;
            self.talk_cut = self.session.is_some();
            waiting = true;
            log("talk: ended, no brain");
        }
        if self.wake_word.heard {
            self.wake_word.heard = false;
            self.view.wake.heard = false;
            waiting = true;
        }
        if !self.live_on
            && matches!(
                self.view.buddy,
                BuddyState::Thinking | BuddyState::Listening | BuddyState::Working
            )
        {
            waiting = true;
        }
        if waiting {
            self.show_error(short);
        }
        waiting
    }

    /// Why Heffy cannot think now, from what it knows, or None while a
    /// brain is connected or on its way.
    fn cant_think(&self) -> Option<CantThink> {
        let say = |short: &str, line: String, fix: &str| {
            Some(CantThink {
                short: short.into(),
                line: format!("Heffy can\u{2019}t think right now: {line}"),
                fix: fix.into(),
                saved: self.saved_ask.is_some(),
            })
        };
        if !self.settings.disclosure_accepted {
            return None;
        }
        let vendor = model_step::vendor_of(&self.settings.provider);
        let refused = self.view.connect.checks.get(&vendor).filter(|c| {
            !c.ok && c.problem.as_deref() == Some("key") && self.settings.provider.ends_with(&format!(":{}", c.model))
        });
        if let Some(c) = refused {
            return say(
                "Key not accepted",
                format!("{} {}", lower_first(&c.message), "Paste a working key to fix it."),
                "connect",
            );
        }
        if let Some(n) = &self.view.connect.needed {
            if matches!(self.conn, Conn::Off | Conn::Failed(_)) {
                return say("No model connected", lower_first(n), "connect");
            }
        }
        if !matches!(self.conn, Conn::Failed(_)) {
            return None;
        }
        match &self.no_brain {
            Some(NoBrain::Port(who)) => say(
                "Port taken by another program",
                format!(
                    "another program is using the port Heffy needs. Quit {}, or open Settings \u{2192} Models.",
                    who.as_deref().unwrap_or("it")
                ),
                "brain",
            ),
            Some(NoBrain::Stopped(why)) => say("Heffy stopped", lower_first(why), "retry"),
            Some(NoBrain::Failed(why)) => say("Heffy is not running", lower_first(why), "retry"),
            None => match &self.conn {
                Conn::Failed(why) => say("Heffy is not running", lower_first(why), "retry"),
                _ => None,
            },
        }
    }

    /// Setup ends with speech to text on a cloud service that has no saved
    /// key ("Skip voice for now" keeps the default, OpenAI): every talk would
    /// fail at the brain. It moves to a model on this PC instead, one already
    /// downloaded when there is one, and says so in a notice. Your own server
    /// (its key is optional) and a DeepSeek brain that turns speech into text
    /// itself (`speech_by_model`) are left alone.
    fn speech_without_key(&mut self) {
        let s = &self.settings;
        let Some(stt) = crate::brainhost::stt_spec(s).filter(|_| !s.voice_local) else {
            return;
        };
        let keys = &self.view.keys;
        let has = |env: &str| keys.iter().any(|k| k.env == env && k.set);
        if crate::brainhost::is_custom_stt(&stt) || crate::brainhost::speech_by_model(s, has) {
            return;
        }
        let Some(env) = crate::brainhost::stt_key_env(&stt).filter(|e| !has(e)) else {
            return;
        };
        let installed = self.view.speech_models.iter().find(|m| m.installed);
        let spec = installed.map_or(crate::brainhost::DEFAULT_SPEECH_MODEL.to_string(), |m| m.spec.clone());
        let model = self.view.speech_models.iter().find(|m| m.spec == spec);
        let name = model.map_or(spec.clone(), |m| m.name.clone());
        let after = if installed.is_some() {
            "It is already downloaded.".to_string()
        } else {
            let size = model
                .and_then(|m| m.size_mb)
                .map(|mb| format!(" ({mb:.0} MB)"))
                .unwrap_or_default();
            format!("Download it once{size} in Settings \u{2192} Voice before you talk.")
        };
        let line = format!(
            "Speech to text was set to {}, but no {env} is saved, so I turn your voice into text on this PC with {name} instead. {after}",
            stt_company(&stt)
        );
        log(&format!("setup: speech {stt} has no key, now {spec} on this PC"));
        let mut new = self.settings.clone();
        new.voice_local = true;
        new.speech_model = Some(spec);
        self.save_settings(new);
        self.notice(line);
    }

    /// A model on this PC is chosen for speech to text, the first status
    /// check is done, and the model is not there: the talk key says so at
    /// once instead of recording speech nothing can read.
    fn speech_model_missing(&self) -> Option<String> {
        if !self.settings.voice_local {
            return None;
        }
        let spec = crate::brainhost::stt_spec(&self.settings)?;
        let m = self.view.speech_models.iter().find(|m| m.spec == spec)?;
        if m.installed || m.checking {
            return None;
        }
        Some(if m.progress.is_some() {
            format!("I can\u{2019}t hear you yet: {} is still downloading.", m.name)
        } else {
            format!(
                "I can\u{2019}t hear you yet: the speech model {} is not on this PC. Download it in Settings \u{2192} Voice.",
                m.name
            )
        })
    }

    /// The brain could not turn a push to talk into text and has no speech
    /// model of its own to try (`speech_fallback`). The way out that stays
    /// on this PC is a speech model from Settings > Voice: say so. Nothing is
    /// downloaded or switched here; the person presses the button.
    fn speech_fallback_line(&self) -> Option<String> {
        let models = &self.view.speech_models;
        if models.iter().any(|m| m.checking) {
            return None; // the first status check is not done: claim nothing
        }
        if let Some(m) = models.iter().find(|m| m.progress.is_some()) {
            // Same sentence as `speech_model_missing`: the panel already maps it.
            return Some(format!("I can\u{2019}t hear you yet: {} is still downloading.", m.name));
        }
        if models.iter().any(|m| m.installed) {
            return None; // the brain already tried it; offering it again helps nobody
        }
        Some(
            "Speech to text did not work, and no speech model is on this PC to use instead. Download one in Settings \u{2192} Voice."
                .into(),
        )
    }

    /// On in Settings, agreed to, but not listening now: the short reason.
    fn wake_off_reason(&self) -> Option<String> {
        let s = &self.settings;
        if !s.wake_on || !self.wake_armed || !s.disclosure_accepted {
            return None;
        }
        if self.view.wake.listening
            || self.wake_word.heard
            || self.listening
            || self.live_on
            || self.wake_test.running()
        {
            return None;
        }
        let why = if self.desk_away {
            return Some("Wake word paused: Windows is locked".into());
        } else if self.conn != Conn::Connected || self.session.is_none() {
            "no brain"
        } else if !self.brain_owned || !self.brain_wake {
            "this brain cannot"
        } else if !self.view.wake.model.installed {
            "no detector"
        } else if self
            .wake_key()
            .is_some_and(|k| self.wake_word.refused.as_ref() == Some(&k))
        {
            self.wake_word.fail.unwrap_or("detector failed")
        } else if self.wake_word.asked.is_some() {
            return None; // asked the brain; it says on in a moment
        } else {
            "microphone closed"
        };
        Some(format!("Wake word off: {why}"))
    }

    fn after(&mut self, d: Duration, t: Timer) {
        self.timers.retain(|(_, x)| *x != t);
        self.timers.push((Instant::now() + d, t));
    }

    fn run_timers(&mut self) {
        let now = Instant::now();
        let (due, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.timers)
            .into_iter()
            .partition(|(at, _)| *at <= now);
        self.timers = keep;
        for (_, t) in due {
            match t {
                Timer::Reconnect => self.connect(),
                Timer::Insert(text) => {
                    if self.conn == Conn::Connected {
                        self.insert_pending = Some(Instant::now());
                        self.send(Inbound::InsertAnswer(text));
                    } else {
                        self.notice("Not connected to the brain.");
                    }
                }
                Timer::BrainCheck => {
                    if self.brain_owned {
                        self.ports.brain.send(BrainReq::Check);
                        self.after(BRAIN_CHECK_EVERY, Timer::BrainCheck);
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------ connection

    fn close_session(&mut self) {
        self.chosen_mode = None;
        self.brain_wake = false;
        self.brain_wake_test = false;
        lock(&self.route).tx = None;
        self.wake_off(false);
        self.wake_test_end("the brain is gone", Some(WAKE_TEST_LOST.into()), false);
        if let Some(s) = self.session.take() {
            s.close();
        }
        // Its tasks, commands and insert ended with it.
        if self.active_task.take().is_some() {
            self.rest_companion();
        }
        self.open_tasks.clear();
        self.launches.clear();
        self.view.brain_unverified = false;
        self.in_flight.clear();
        self.act_seen = None;
        self.insert_pending = None;
        self.session_serial += 1;
        self.drop_confirm();
        if self.conn == Conn::Connected || self.conn == Conn::Connecting {
            self.conn = Conn::Off;
        }
    }

    /// Start the brain if needed (and allowed), then open the session.
    pub fn connect(&mut self) {
        self.timers.retain(|(_, t)| *t != Timer::Reconnect);
        self.generation += 1;
        self.close_session();
        self.brain_at = None;
        self.brain_moved = None;
        if !self.settings.disclosure_accepted {
            self.conn = Conn::Off;
            self.effects.push(Effect::ShowOnboarding);
            return;
        }
        let s = self.effective();
        if let Err(e) = heffy_client_core::transport::loopback_addr(s.brain_url.trim()) {
            let why = format!("The address in Settings does not work ({e}). Use ws://127.0.0.1:8765/v1/session.");
            self.brain_failed(why);
            return;
        }
        if s.capture_mode.trim() == "private" && private_app(&s).is_none() {
            self.brain_failed("Private mode shares one app: pick it in Settings.".into());
            return;
        }
        if s.provider.trim().is_empty() {
            self.view.connect.needed = Some("No model is connected yet.".into());
            self.brain_failed("No model is connected yet.".into());
            return;
        }
        // 026-B2: decide the effective mode before the brain session starts;
        // `open_session` opens it in this mode (no transient other mode).
        self.chosen_mode = Some(effective_mode(&s));
        self.conn = Conn::Starting;
        self.view.brain = BrainView {
            state: BrainState::Starting,
            detail: Some(if s.auto_start_brain {
                "Starting Heffy".into()
            } else {
                "Looking for Heffy".into()
            }),
        };
        let keys = if s.auto_start_brain {
            self.ports.keys.brain_keys(&s)
        } else {
            Vec::new()
        };
        if s.auto_start_brain {
            self.note_model_needed(&s, &keys);
        }
        log(&format!("connect #{}: {}", self.generation, s.brain_url));
        // app.log redacts what brain.log redacts (S7c).
        applog::set_secrets(keys.iter().map(|(_, v)| v.clone()).collect());
        let private = private_app(&s);
        self.ports.brain.send(BrainReq::Ensure {
            generation: self.generation,
            settings: Box::new(s),
            keys,
            private,
        });
    }

    fn brain_failed(&mut self, why: String) {
        log(&format!("brain: {why}"));
        self.close_session();
        self.conn = Conn::Failed(why.clone());
        self.view.brain = BrainView {
            state: BrainState::Failed,
            detail: Some(why.clone()),
        };
        let live = self.live_on;
        self.fail_pending(&why);
        if live {
            self.show_error("No brain to talk to: Live is off");
        }
    }

    fn on_internal(&mut self, m: Internal) {
        match m {
            Internal::Brain { generation, view, done } => {
                if generation != self.generation {
                    return; // a newer connect owns the session now
                }
                match done {
                    None => self.view.brain = view,
                    Some(d) => self.brain_done(view, d),
                }
            }
            Internal::BrainStopped => {
                if let Some(speech) = self.models.repair_install.take() {
                    self.ports
                        .speech_models
                        .send(SpeechReq::Offline(super::offline::OfflineReq::Install { speech }));
                }
            }
            Internal::HomeAccessRepaired { generation, result } => {
                if generation != self.generation {
                    return;
                }
                match result {
                    Ok(()) => {
                        self.brain_failures = 0;
                        self.connect();
                    }
                    Err(error) => {
                        self.view.brain.state = BrainState::HomeAccessDenied;
                        self.view.brain.detail = Some(match &self.conn {
                            Conn::Failed(why) => format!("{why} {error}"),
                            _ => error,
                        });
                    }
                }
            }
            Internal::BrainExited(why) => {
                if !self.brain_owned {
                    return;
                }
                self.brain_owned = false;
                self.brain_failures += 1;
                self.no_brain = Some(NoBrain::Stopped(why.clone()));
                self.brain_failed(why.clone());
                if self.brain_failures <= BRAIN_RETRIES {
                    let wait = Duration::from_secs(2 * u64::from(self.brain_failures));
                    self.notice(format!(
                        "Heffy stopped; starting it again ({} of {BRAIN_RETRIES}).",
                        self.brain_failures
                    ));
                    self.after(wait, Timer::Reconnect);
                } else {
                    self.notice("Heffy keeps stopping. Fix the problem above, then press Retry.");
                }
            }
            Internal::Mic { generation, msg } => self.on_mic(generation, msg),
            Internal::Overlay { serial, cmd } => {
                // A late line of a session that is gone is not drawn.
                if serial == self.session_serial && self.session.is_some() {
                    self.trace(format!("draw:{}", overlay_kind(&cmd)));
                    self.overlay(cmd);
                }
            }
            Internal::Speech(m) => self.on_speech(m),
            Internal::Connect(m) => self.on_connect(m),
            Internal::Update(m) => self.on_update(m),
            Internal::Diag(d) => self.on_diag_done(d),
        }
    }

    fn brain_done(&mut self, view: BrainView, d: BrainDone) {
        // "ours" means something only for a brain that runs: a brain that
        // was not started (no key, no model) is not "not ours" (owner's
        // log, 17.12.2026). The reason follows on its own line.
        match view.state {
            BrainState::Ready => log(&format!(
                "brain: ready ({})",
                if d.owned {
                    "started by Heffy"
                } else {
                    "not started by Heffy"
                }
            )),
            ref other => log(&format!("brain: {other:?}, not started")),
        }
        if let Some(spec) = self.models.remove_after_brain.take() {
            self.remove_model_now(spec);
        }
        match view.state {
            BrainState::Ready => self.no_brain = None,
            _ => {
                let why = view.detail.clone().unwrap_or_else(|| "Heffy is not available.".into());
                self.no_brain = Some(if view.state == BrainState::Foreign {
                    NoBrain::Port(d.held_by.clone())
                } else {
                    NoBrain::Failed(why.clone())
                });
                self.brain_failed(why);
                self.view.brain = view;
                return;
            }
        }
        let target = match d.target {
            Ok(t) => t,
            Err(why) => {
                self.view.brain = view;
                self.brain_failed(why);
                return;
            }
        };
        self.brain_owned = d.owned;
        self.brain_at = d.url.filter(|_| d.owned);
        self.brain_moved = d.moved.filter(|_| d.owned);
        if d.owned {
            self.after(BRAIN_CHECK_EVERY, Timer::BrainCheck);
        }
        self.view.brain = BrainView {
            state: BrainState::Ready,
            detail: Some("Connecting".into()),
        };
        self.open_session(target);
    }

    fn open_session(&mut self, target: Option<Target>) {
        let s = self.effective();
        // 026-B2: the mode decided in `connect` before the brain started; a
        // direct call without one takes the effective mode now.
        let (mode, why) = self.chosen_mode.take().unwrap_or_else(|| effective_mode(&s));
        self.clear_mode_notice_unless(mode);
        let mut cfg = ClientConfig::new(CLIENT_NAME);
        cfg.platform = Some("windows".into());
        cfg.mode = mode;
        cfg.drive_consent = s.drive_consent || mode == Mode::Drive;
        cfg.confirm = ConfirmPolicy::Ask;
        cfg.confirmations = Some(s.confirm_risky);
        cfg.confirm_countdown = crate::seal::clamp_countdown(s.countdown);
        cfg.extra_capabilities = capabilities(&s);
        cfg.open_launch = self.brain_owned;
        if self.brain_owned {
            cfg.extra_capabilities.push("voice.mode".into());
        }
        if let Some(t) = &target {
            cfg.scope = CaptureScope::Private {
                display: t.display,
                binding: t.binding,
                name: t.name.clone(),
            };
        }
        let owner = if self.brain_owned {
            self.ports.brain.owner()
        } else {
            None
        };
        // The serial this session gets below: its draw lines carry it.
        let serial = self.session_serial + 1;
        let drawing = s
            .drawing_on
            .then(|| super::drawing::hook(self.internal_tx.clone(), self.wake.clone(), serial));
        // `copy` (a screenshot to the clipboard) always; drawing when it is on.
        let line_hook = Some(super::clipboard::hook(drawing));
        // Issue #11: the session asks the ledger before every step and
        // tells it what came of the steps it let run.
        let ledger_hook = Some(super::ledger::hook(self.ledger.clone()));
        let plan = SessionPlan {
            cfg,
            // Our own brain where it listens this run; else the URL in Settings.
            url: self
                .brain_at
                .clone()
                .filter(|_| self.brain_owned)
                .unwrap_or_else(|| s.brain_url.trim().to_string()),
            background: mode == Mode::Background,
            target: target.as_ref().map(|t| t.binding),
            line_hook,
            ledger_hook,
        };
        match (self.ports.sessions)(plan, owner) {
            Ok(link) => {
                self.session = Some(link);
                self.session_serial = serial;
                self.session_mode = mode.as_str().into();
                self.conn = Conn::Connecting;
                self.overlay(OverlayCmd::VisibleToCapture { visible: s.see_heffy });
                if let Some(why) = why {
                    self.set_mode_notice_for(mode, why);
                }
                log(&format!("session: mode {}", mode.as_str()));
            }
            Err(e) => self.brain_failed(format!("Could not start the session: {e}")),
        }
    }

    // ------------------------------------------------------------ actions

    pub fn on_action(&mut self, a: UiAction) {
        match a {
            UiAction::Ask { text } => self.ask(&text, false),
            UiAction::TalkDown => self.talk_down(),
            UiAction::TalkUp => self.talk_up(),
            UiAction::Live { on } => self.set_live(on),
            UiAction::Stop => {
                self.pending.clear();
                self.ports.speech.stop();
                // 026-B5 review round 2: Stop sends the explicit cancel for
                // an open follow-up recording right away, never AudioEnd.
                self.cancel_followup("stopped");
                // Talk sound kept here while the brain is starting, of a
                // recording still held or already released, is dropped (its
                // waiting end went with `pending`).
                // One lock for both: a microphone chunk checks the generation
                // and appends under this same lock, so none slips in between.
                let held = self.listening && !self.live_on;
                if held {
                    // Stop while the talk key is held: the rest of this
                    // recording is no longer routed anywhere.
                    self.mic_gen += 1;
                }
                let mut r = lock(&self.route);
                if held {
                    r.generation = self.mic_gen;
                }
                r.buffer.clear();
                drop(r);
                self.send(Inbound::Stop);
                self.rest_companion();
            }
            UiAction::ConfirmReply { id, ok, injected } => self.confirm_reply(id, ok, injected),
            UiAction::ConfirmShown { id } => {
                if let Some(c) = self.confirm.as_mut().filter(|c| c.id == id) {
                    c.shown = Instant::now();
                }
            }
            UiAction::SettingsAnswer { keep, injected } => self.settings_answer(keep, injected),
            UiAction::SetMode { mode } => {
                if mode.trim() == "drive" && self.settings.mode != "drive" && self.busy() {
                    self.refuse("Drive mode");
                } else {
                    self.set_mode(&mode)
                }
            }
            UiAction::ChooseStartMode { mode } => self.choose_start_mode(&mode),
            UiAction::BackgroundHint { id, enable, injected } => {
                if !injected && self.background_hint().as_deref() == Some(&id) {
                    if enable {
                        self.background_requested = true;
                        self.background_by_click = true;
                        self.apply_background_request();
                    } else {
                        self.settings.background_hint_dismissed = true;
                        self.persist();
                    }
                }
            }
            UiAction::RunForReal { task_id, injected } => self.run_for_real(task_id, injected),
            UiAction::WorkIn { task_id, injected } => self.work_in(task_id, injected),
            UiAction::SaveSettings { settings } => match weakens_safety(&self.settings, &settings) {
                Some(what) if self.busy() => self.refuse(what),
                _ => self.save_settings(settings),
            },
            UiAction::SaveKey { env, value } => {
                if self.busy() {
                    self.refuse("API keys");
                } else {
                    let r = self.ports.keys.set(&env, &value);
                    self.key_changed(&env, r);
                }
            }
            UiAction::DeleteKey { env } => {
                if self.busy() {
                    self.refuse("API keys");
                } else {
                    let r = self.ports.keys.delete(&env);
                    self.key_changed(&env, r);
                }
            }
            UiAction::CopyAnswer => {
                // The real shell copies by itself and only tells us.
                if let Some(a) = self.view.answer.clone().filter(|_| !self.opts.shell_pages) {
                    match (self.ports.clipboard)(&a) {
                        Ok(()) => self.notice("Copied"),
                        Err(e) => self.notice(format!("Could not copy: {e}")),
                    }
                }
            }
            UiAction::InsertAnswer => {
                if let Some(a) = self.view.answer.clone() {
                    // The panel goes first, so focus returns to the user's app.
                    self.effects.push(Effect::HidePanel);
                    self.after(INSERT_DELAY, Timer::Insert(a));
                }
            }
            UiAction::DismissAnswer => self.view.answer = None,
            UiAction::Replay { task_id } => {
                let title = self.history.get(&task_id).map(|i| i.title.clone());
                match title {
                    Some(t) => {
                        // History's "Replay in Dry-run".
                        if self.settings.mode != "dry-run" {
                            self.set_mode("dry-run");
                        }
                        self.ask(&t, true);
                    }
                    None => self.notice("That task is no longer in History."),
                }
            }
            UiAction::RetryBrain => {
                self.brain_failures = 0;
                self.connect();
            }
            UiAction::RepairHomeAccess { injected } => {
                if !injected && self.view.brain.state == BrainState::HomeAccessDenied {
                    self.view.brain.state = BrainState::Starting;
                    self.view.brain.detail =
                        Some("Heffy is waiting for Windows to restore access to its data folder.".into());
                    self.ports.brain.send(BrainReq::RepairHomeAccess {
                        generation: self.generation,
                    });
                }
            }
            UiAction::InstallSpeechModel { spec } => self.install_model(spec),
            UiAction::RemoveSpeechModel { spec } => self.remove_model(spec),
            UiAction::CancelSpeechModel => {
                if self.models.installing.is_some() {
                    self.ports.speech_models.send(SpeechReq::Cancel);
                }
            }
            UiAction::AcceptDisclosure => {
                self.settings.disclosure_accepted = true;
                self.persist();
                let live = std::mem::take(&mut self.wants_live);
                self.connect();
                if live {
                    self.set_live(true);
                }
            }
            UiAction::FinishOnboarding => {
                self.settings.onboarded = true;
                self.speech_without_key();
                self.persist();
                self.arm_wake();
                self.effects.push(Effect::ShowPanel);
            }
            UiAction::WakeSetup => self.arm_wake(),
            UiAction::WakeTestStart { injected } => self.wake_test_start(injected),
            UiAction::WakeTestStop => self.wake_test_end("cancelled", None, true),
            UiAction::CheckStt { spec, base_url } => self.check_stt(spec, base_url),
            // The real shell opens and hides its pages itself and forwards
            // the action; headless and tests get the effect from here.
            UiAction::OpenPanel => self.page(Effect::ShowPanel),
            UiAction::OpenSettings | UiAction::OpenSettingsAt { .. } => {
                self.view.microphones = (self.ports.microphones)();
                self.check_models();
                self.on_this_pc_plan();
                self.probe_model_step();
                self.page(Effect::ShowSettings);
            }
            UiAction::OpenHistory => self.page(Effect::ShowHistory),
            UiAction::OpenOnboarding => {
                self.check_models();
                self.on_this_pc_plan();
                self.probe_model_step();
                self.page(Effect::ShowOnboarding);
            }
            a @ (UiAction::OpenConnect
            | UiAction::ConnectCheck { .. }
            | UiAction::ConnectAccounts
            | UiAction::ConnectLocal
            | UiAction::ConnectLogin
            | UiAction::UseSubscription { .. }
            | UiAction::RemoveCustom { .. }) => self.on_connect_action(a),
            a @ (UiAction::OnThisPcPlan
            | UiAction::KeepOnThisPc
            | UiAction::CancelOnThisPc
            | UiAction::RemoveOnThisPc) => self.on_this_pc_action(a),
            a @ (UiAction::CheckUpdates { .. }
            | UiAction::RestartToUpdate { .. }
            | UiAction::UpdateNoticeShown
            | UiAction::UpdateNotice { .. }
            | UiAction::DismissUpdateRefusal
            | UiAction::RepairInstallation { .. }) => self.on_update_action(a),
            UiAction::ExportDiagnostics {} => self.on_diag_action(),
            UiAction::HidePanel => self.page(Effect::HidePanel),
            UiAction::Quit { injected } => {
                log("quit");
                if injected {
                    // Quitting is always allowed; installing needs a real click.
                    self.update_quit_ignored();
                } else {
                    self.update_on_quit();
                }
                self.shutdown();
                self.quit = true;
                self.effects.push(Effect::Quit);
            }
        }
    }

    // ------------------------------------------------------------ confirmations

    /// A task runs or Live listens: the agent may be acting on the screen,
    /// and what it sees (a page, a document) could tell it to open
    /// Heffy's own windows. Keys and safety settings stay as they are.
    /// Typing the answer into the user's app and commands from outside a
    /// task (an MCP client's `act`) count as well (S7g).
    pub fn busy(&self) -> bool {
        let now = Instant::now();
        self.active_task.is_some()
            || self.live_on
            || self.timers.iter().any(|(_, t)| matches!(t, Timer::Insert(_)))
            || within(self.insert_pending, now, ACT_STUCK)
            || within(self.act_seen, now, ACT_QUIET)
            || self.in_flight.values().any(|t| within(Some(*t), now, ACT_STUCK))
    }

    /// Says in the panel why a change did not happen.
    fn refuse(&mut self, what: &str) {
        log(&format!("refused while busy: {what}"));
        self.trace(format!("refused:{what}"));
        self.notice(format!(
            "Stop the task first: Heffy does not change {what} while the agent acts on the screen or Live is on."
        ));
    }

    /// Answers only the request that waits now. A "no" always counts; a
    /// "yes" only from a real click (not posted by a program) and not in
    /// the first moments of the request.
    fn confirm_reply(&mut self, id: String, ok: bool, injected: bool) {
        if injected {
            log("confirm: a synthetic click was ignored");
            self.trace("confirm_ignored".into());
            return;
        }
        if !self.confirm.as_ref().is_some_and(|c| c.id == id) {
            log("confirm: an answer to a request that is not waiting was ignored");
            self.trace("confirm_stale".into());
            return;
        }
        if ok
            && let Some(c) = self.confirm.as_mut().filter(|c| c.id == id)
            && c.shown.elapsed() < CONFIRM_SETTLE
        {
            // U3-4: an early Yes starts the wait again (a double click's
            // second press, a burst timed to the settle).
            c.shown = Instant::now();
            log("confirm: a click right after the request appeared was ignored");
            self.trace("confirm_settle".into());
            return;
        }
        if ok && self.confirm.as_ref().is_some_and(|c| c.wake) {
            // The person's own yes to a heard request: like a new request of
            // theirs, it clears a stop they made (S17, S19).
            log("wake: the person said yes to a heard request");
            self.send(Inbound::Resume);
        }
        self.send(Inbound::Confirm { id, ok });
    }

    /// The request is over (answered, timed out, withdrawn or the session
    /// gone): the panel's card goes, and the pill with it.
    fn drop_confirm(&mut self) {
        if let Some(c) = self.confirm.take() {
            self.overlay(OverlayCmd::ConfirmDone { id: c.id });
        }
    }

    // ------------------------------------------------------------ speech models

    /// Ask the brain which models are on this PC (Settings and onboarding
    /// open). Not while one is downloaded or removed.
    fn check_models(&mut self) {
        if self.models.status_running || self.models.installing.is_some() || self.models.removing.is_some() {
            return;
        }
        self.models.status_running = true;
        self.ports.speech_models.send(SpeechReq::Status);
    }

    fn model_mut(&mut self, spec: &str) -> Option<&mut SpeechModelView> {
        if spec == WAKE_MODEL {
            return Some(&mut self.view.wake.model);
        }
        self.view.speech_models.iter_mut().find(|m| m.spec == spec)
    }

    fn install_model(&mut self, spec: String) {
        let wake = spec == WAKE_MODEL;
        if super::speech::info(&spec).is_none() && !wake {
            self.notice(format!("Unknown speech model {spec:?}"));
            return;
        }
        if self.models.installing.is_some() || self.models.removing.is_some() {
            self.notice("Wait for the speech model being downloaded or removed first.");
            return;
        }
        if let Some(why) = self.view.speech_problem.clone().filter(|_| !wake) {
            self.notice(why);
            return;
        }
        self.models.installing = Some(spec.clone());
        if let Some(m) = self.model_mut(&spec) {
            m.progress = Some(0.0);
            m.error = None;
        }
        self.trace(format!("model_install:{spec}"));
        self.ports.speech_models.send(SpeechReq::Install(spec));
    }

    /// The model in use goes back to cloud speech first; its files go once
    /// the brain that loaded them has restarted.
    fn remove_model(&mut self, spec: String) {
        if self.models.installing.is_some() || self.models.removing.is_some() {
            self.notice("Wait for the speech model being downloaded or removed first.");
            return;
        }
        if let Some(m) = self.model_mut(&spec) {
            m.removing = true;
            m.error = None;
        }
        self.models.removing = Some(spec.clone());
        if spec == WAKE_MODEL {
            // No model, no listening for the name.
            if self.settings.wake_on {
                let mut s = self.settings.clone();
                s.wake_on = false;
                self.save_settings(s);
            }
            self.wake_off(true);
            self.remove_model_now(spec);
            return;
        }
        let in_use = self.settings.speech_model.as_deref() == Some(spec.as_str());
        if in_use {
            let mut s = self.settings.clone();
            let was_local = s.voice_local;
            s.speech_model = None;
            s.voice_local = false;
            let restarts = was_local && self.brain_owned && self.conn != Conn::Off;
            self.save_settings(s);
            if was_local && !self.settings.voice_local && super::offline::on_this_pc(&self.settings.provider) {
                self.notice(
                    "There is no speech model left on this PC, so Heffy cannot hear you until you download one in Settings > Models.",
                );
            }
            if restarts {
                self.models.remove_after_brain = Some(spec);
                return;
            }
        }
        self.remove_model_now(spec);
    }

    fn remove_model_now(&mut self, spec: String) {
        self.trace(format!("model_remove:{spec}"));
        self.ports.speech_models.send(SpeechReq::Remove(spec));
    }

    fn on_speech(&mut self, m: SpeechMsg) {
        match m {
            SpeechMsg::Status { ready, problem } => {
                self.models.status_running = false;
                self.trace(format!("model_status:{}", ready.join(",")));
                self.view.speech_problem = problem;
                for v in self.view.speech_models.iter_mut() {
                    v.checking = false;
                    v.installed = ready.contains(&v.spec);
                }
            }
            SpeechMsg::Progress { spec, progress } => {
                if self.models.installing.as_deref() == Some(spec.as_str())
                    && let Some(m) = self.model_mut(&spec)
                {
                    m.progress = Some(progress);
                }
            }
            SpeechMsg::Installed { spec } => {
                self.trace(format!("model_installed:{spec}"));
                self.models.installing = None;
                if let Some(m) = self.model_mut(&spec) {
                    m.progress = None;
                    m.installed = true;
                    m.checking = false;
                }
                if spec == WAKE_MODEL {
                    // Listening starts on the next pass when it is on.
                    self.wake_word.refused = None;
                    self.view.wake.error = None;
                    return;
                }
                // As macOS: the model just downloaded is the one used. A new
                // model restarts the brain with it.
                let mut s = self.settings.clone();
                s.voice_local = true;
                s.speech_model = Some(spec);
                if s != self.settings {
                    self.save_settings(s);
                }
            }
            SpeechMsg::Removed { spec } => {
                self.trace(format!("model_removed:{spec}"));
                self.models.removing = None;
                if let Some(m) = self.model_mut(&spec) {
                    m.removing = false;
                    m.installed = false;
                }
            }
            SpeechMsg::Cancelled { spec } => {
                self.trace(format!("model_cancelled:{spec}"));
                self.models.installing = None;
                if let Some(m) = self.model_mut(&spec) {
                    m.progress = None;
                }
            }
            SpeechMsg::WakeStatus { ready, problem } => {
                self.trace(format!("wake_model:{ready}"));
                let m = &mut self.view.wake.model;
                m.checking = false;
                m.installed = ready;
                if let Some(p) = problem {
                    self.view.wake.error = Some(p);
                } else if !ready && self.settings.wake_on && self.wake_armed && !self.wake_word.auto_installed {
                    // On, but the model is gone (or never came): fetch it once.
                    self.wake_word.auto_installed = true;
                    self.install_model(WAKE_MODEL.into());
                }
            }
            SpeechMsg::Checked {
                spec,
                base_url,
                ok,
                message,
            } => {
                self.trace(format!("stt_checked:{spec}:{ok}"));
                if let Some(c) = self
                    .view
                    .stt_check
                    .as_mut()
                    .filter(|c| c.spec == spec && c.base_url == base_url)
                {
                    c.running = false;
                    c.ok = ok;
                    c.message = short(&message);
                }
            }
            SpeechMsg::Offline(m) => self.on_offline(m),
            SpeechMsg::Failed { spec, why } => {
                self.trace(format!("model_failed:{spec}"));
                log(&format!("speech model {spec}: {}", short(&why)));
                if self.models.installing.as_deref() == Some(spec.as_str()) {
                    self.models.installing = None;
                }
                let removing = self.models.removing.as_deref() == Some(spec.as_str());
                if removing {
                    self.models.removing = None;
                }
                if let Some(m) = self.model_mut(&spec) {
                    m.progress = None;
                    m.removing = false;
                    m.error = Some(why);
                }
                if removing {
                    // Some files may remain: show what is really on disk.
                    self.check_models();
                }
            }
        }
    }

    fn page(&mut self, e: Effect) {
        if !self.opts.shell_pages {
            self.effects.push(e);
        }
    }

    /// Stores the settings: the safety fields' copy in Credential Manager,
    /// then the file. While Heffy asks about the file's values (U3-2) the
    /// file keeps its own safety values and nothing is stored in Credential
    /// Manager, so a failed read there destroys nothing.
    fn persist(&mut self) -> bool {
        // A schema newer than this build is kept exactly as it is for the
        // whole session: never rewrite either document.
        if self.settings_read_only {
            return false;
        }
        let mut file = self.settings.clone();
        if let Some((asked, _)) = &self.settings_ask {
            file = crate::seal::Safety::of(asked).apply(&file);
            if let Err(e) = crate::settings::save_to(&self.ports.data_dir, &file) {
                self.notice(format!("Settings were not saved: {e}"));
            }
            return false;
        }
        if let Err(e) = self.ports.keys.safety_write(&self.settings) {
            self.notice(format!("Settings were not saved: {e}"));
            return false;
        }
        if let Err(e) = crate::settings::save_to(&self.ports.data_dir, &file) {
            self.notice(format!("Settings were not saved: {e}"));
        }
        true
    }

    /// Reconnect only what already runs (or tried to).
    fn reconnect_if_running(&mut self) {
        if self.settings.disclosure_accepted && self.conn != Conn::Off {
            self.connect();
        }
    }

    fn key_changed(&mut self, env: &str, r: Result<(), String>) {
        self.view.keys = self.ports.keys.status();
        match r {
            Ok(()) => {
                log(&format!("key {env} changed"));
                let s = self.effective();
                if s.auto_start_brain && crate::brainhost::key_envs_for(&s).contains(&env) {
                    // The brain we start reads keys at launch: restart it.
                    self.brain_failures = 0;
                    self.reconnect_if_running();
                }
            }
            Err(e) => self.notice(e),
        }
    }

    fn set_mode(&mut self, mode: &str) {
        let Some(m) = Mode::parse(mode) else {
            self.notice(format!("Unknown mode {mode:?}"));
            return;
        };
        if m == Mode::Drive && !self.settings.drive_consent {
            // Picking Drive is the OK.
            self.allow_acting();
            return;
        }
        if self.settings.mode == mode {
            return;
        }
        self.clear_mode_notice();
        self.settings.mode = mode.into();
        self.view.dry_run = None;
        self.view.opened = None;
        self.work_in = None;
        self.persist();
        if self.session.is_some() || self.conn != Conn::Off {
            self.connect();
        }
    }

    /// Setup's "do things for me, or only show me?". "drive" is Heffy doing
    /// the task on the whole screen: choosing it (or continuing past setup's
    /// line that says so) is the one-time consent Drive needs, asked nowhere
    /// else. "background" and "dry-run" stay as choices; Guide stays in the
    /// panel.
    fn choose_start_mode(&mut self, mode: &str) {
        if !matches!(mode, "drive" | "background" | "dry-run") {
            self.notice(format!("Unknown start mode {mode:?}"));
            return;
        }
        if mode == "drive" {
            if !self.allow_acting() {
                return;
            }
        } else {
            self.set_mode(mode);
        }
        if self.settings.mode == mode && !self.settings.start_mode_chosen {
            self.settings.start_mode_chosen = true;
            self.persist();
        }
        log(&format!("setup: starts in {mode}"));
    }

    /// The person's own OK to let Heffy do the task on the whole screen
    /// (setup, "Do it" in the panel, "Do it for real"): Drive and its consent,
    /// saved, and a new session when either changed. False when the agent is
    /// acting (it waits, as every safety setting does).
    fn allow_acting(&mut self) -> bool {
        if self.busy() && (self.settings.mode != "drive" || !self.settings.drive_consent) {
            self.refuse("Drive mode");
            return false;
        }
        let changed = self.settings.mode != "drive" || !self.settings.drive_consent || !self.settings.start_mode_chosen;
        self.settings.drive_consent = true;
        self.settings.mode = "drive".into();
        self.settings.start_mode_chosen = true;
        if changed {
            self.view.dry_run = None;
            self.view.opened = None;
            self.work_in = None;
            self.persist();
            if self.session.is_some() || self.conn != Conn::Off {
                self.connect();
            }
        }
        true
    }

    fn background_hint(&self) -> Option<String> {
        if self.background_requested
            || self.settings.background_hint_dismissed
            || !matches!(self.settings.mode.as_str(), "dry-run" | "guide")
        {
            return None;
        }
        if let Some(confirm) = &self.confirm {
            return Some(format!("confirm/{}", confirm.id));
        }
        self.view.dry_run.as_ref().map(|done| format!("task/{}", done.task_id))
    }

    fn apply_background_request(&mut self) {
        if self.background_requested && self.confirm.is_none() && !self.busy() {
            self.background_requested = false;
            let by_click = std::mem::take(&mut self.background_by_click);
            if matches!(self.settings.mode.as_str(), "dry-run" | "guide") {
                if (by_click || self.settings.drive_consent) && self.allow_acting() {
                    // The person's own click on "Do it" is the OK Drive needs;
                    // speech alone never gives it. `allow_acting` reconnects
                    // whenever consent or the mode changes, so a Dry-run
                    // session never keeps running after Drive is allowed.
                    self.set_mode_notice_for(
                        Mode::Drive,
                        "I do the tasks you ask for now. I still ask before deleting, sending, paying, passwords, \
                         settings, installing or running commands.",
                    );
                } else if !by_click && !self.settings.drive_consent {
                    self.set_mode("background");
                    self.set_mode_notice_for(
                        Mode::Background,
                        if private_app(&self.settings).is_some() {
                            "I can now work in the app you shared. I still ask before risky steps."
                        } else {
                            "Background mode is on. Choose an app in Settings to let me work inside it."
                        },
                    );
                }
            }
        }
    }

    /// "Do it for real": Background, and the request on screen again. The
    /// person's own click only (`injected` is set by the shell unless the
    /// mouse hook saw a real click on the button), and only for the Dry-run
    /// result the panel shows. `confirm_risky` is untouched, so a risky
    /// step in the rerun still asks.
    fn run_for_real(&mut self, task_id: String, injected: bool) {
        if injected {
            log("run for real: a synthetic click was ignored");
            self.trace("run_for_real:injected".into());
            return;
        }
        let Some(d) = self.view.dry_run.clone().filter(|d| d.task_id == task_id) else {
            log("run for real: not the Dry-run result on screen");
            self.trace("run_for_real:stale".into());
            return;
        };
        if self.busy() {
            self.refuse("the mode");
            return;
        }
        self.view.dry_run = None;
        // The person's own click on "Do it for real" is the OK Drive needs.
        if !self.allow_acting() {
            return;
        }
        log("run for real: Drive, the same request again");
        self.trace("run_for_real".into());
        if self.dry_run_user {
            // The person's request, as they made it; memory has it already.
            self.replays.push(d.title.clone());
            self.ask(&d.title, false);
        } else {
            // Heard after the name: the brain starts it as a wake request
            // again, every wake rule but the Heard question this click answered.
            self.ask_with(&d.title, Inbound::AskHeardAgain { text: d.title.clone() });
        }
    }

    /// "Work in <app>": pick the app the launch step opened for Background
    /// (Share: Private, one app), saved with the seal like any choice. The
    /// person's own click only, on the line the panel shows, and only the app
    /// the client reported: the page names none.
    fn work_in(&mut self, task_id: String, injected: bool) {
        if injected {
            log("work in: a synthetic click was ignored");
            self.trace("work_in:injected".into());
            return;
        }
        let Some((_, exe)) = self.work_in.clone().filter(|(t, _)| *t == task_id) else {
            log("work in: not the opened app on screen");
            self.trace("work_in:stale".into());
            return;
        };
        if !self
            .view
            .opened
            .as_ref()
            .is_some_and(|o| o.task_id == task_id && o.button.is_some())
        {
            return;
        }
        if self.busy() {
            self.refuse("what Heffy shares");
            return;
        }
        let name = self
            .view
            .opened
            .as_ref()
            .map(|o| o.name.clone())
            .unwrap_or_else(|| exe.clone());
        self.view.opened = None;
        self.work_in = None;
        self.view.dry_run = None;
        self.settings.capture_mode = "private".into();
        self.settings.private_app = Some(exe);
        self.settings.mode = "background".into();
        self.persist();
        log("work in: Background in the opened app");
        self.trace("work_in".into());
        self.set_mode_notice(format!(
            "I work inside {name} now. Settings \u{2192} General changes it."
        ));
        if self.session.is_some() || self.conn != Conn::Off {
            self.connect();
        }
    }

    fn save_settings(&mut self, mut new: Settings) {
        // The schema stamp belongs to the controller: a caller that omits it
        // (0) or sends a stale value cannot reset the documents' version.
        new.schema_version = self.settings.schema_version;
        new.talk_idle_s = valid_talk_idle(new.talk_idle_s);
        // The model being removed is not one to keep the voice on.
        let removing = self.models.removing.clone();
        let ready: Vec<String> = self
            .view
            .speech_models
            .iter()
            .filter(|m| m.installed && removing.as_deref() != Some(m.spec.as_str()))
            .map(|m| m.spec.clone())
            .collect();
        on_this_pc::keep_local(&mut new, &ready, &self.view.on_this_pc.speech);
        // A page can only pick a built-in companion; anything else keeps the
        // current one.
        if !crate::companion::known(&new.companion) {
            new.companion = self.settings.companion.clone();
        }
        // Text size and font: a value the app does not know keeps the
        // current one (the pill must be laid out with a face it has).
        if crate::overlay::theme::TextSize::parse(&new.text_size).is_none() {
            new.text_size = self.settings.text_size.clone();
        }
        if crate::overlay::theme::FontChoice::parse(&new.font).is_none() {
            new.font = self.settings.font.clone();
        }
        // The app language: a value the app does not know keeps the current
        // one (a page cannot save "klingon").
        if crate::ui::lang::known_or_auto(&new.ui_language) != new.ui_language {
            new.ui_language = self.settings.ui_language.clone();
        }
        let old = std::mem::replace(&mut self.settings, new);
        // 026-L8-crash-client: revocation takes effect immediately, before
        // any protected write is attempted: the switch turns off, an
        // in-flight POST is cancelled and the durable files make the next
        // start stay off even if the protected write fails or is skipped.
        let revoked = old.crash_reports && !self.settings.crash_reports;
        let revoked_durable = if revoked {
            crate::crash_report::revoke(&self.ports.local_dir, &self.ports.data_dir)
        } else {
            true
        };
        let protected_written = self.persist();
        // The revocation result is honest: the session stays off either way,
        // but when neither the unsealed files nor the protected copy could be
        // written, show the existing settings error so the person knows.
        if revoked
            && !revoked_durable
            && !protected_written
            && !self
                .view
                .notices
                .iter()
                .any(|n| n.starts_with("Settings were not saved"))
        {
            self.notice("Settings were not saved: crash reports could not be turned off on disk");
        }
        if old.crash_reports != self.settings.crash_reports && !revoked {
            if protected_written {
                // 026-L8-crash-client: only a successful protected opt-in
                // write arms uploads in this session; it also removes the
                // revocation marker.
                crate::crash_report::arm(&self.ports.local_dir, &self.ports.data_dir);
            } else {
                // 026-L8-crash-client: the protected write failed or was
                // skipped, so the stored copy still has the old choice. Keep
                // the UI and runtime on that stored choice.
                self.settings.crash_reports = old.crash_reports;
            }
        }
        // 026-L8-crash-client: the offline switch follows the in-memory
        // value the UI shows, never the previously saved provider.
        crate::crash_report::set_offline(super::offline::on_this_pc(&self.settings.provider));
        let s = self.settings.clone();
        // 026-B2: the notice goes with the mode and with the app it names.
        // A mode that stayed can still change what it is true for: another
        // shared app (or Private off) makes "I work inside A now" wrong.
        if old.mode != s.mode
            || effective_mode(&old).0 != effective_mode(&s).0
            || private_app(&old) != private_app(&s)
            || old.capture_mode != s.capture_mode
        {
            self.clear_mode_notice();
        }
        // A key only goes to the address it was saved for, as the model
        // step's custom server keys do: your own speech server's key is
        // forgotten when its address changes.
        let moved = |u: &str| u.trim().trim_end_matches('/').to_ascii_lowercase();
        if !old.stt_base_url.trim().is_empty()
            && moved(&old.stt_base_url) != moved(&s.stt_base_url)
            && self.ports.keys.get("CUSTOM_STT_API_KEY").is_some()
        {
            let r = self.ports.keys.delete("CUSTOM_STT_API_KEY");
            self.key_changed("CUSTOM_STT_API_KEY", r);
            self.notice(
                "Your speech server has a new address, so its old key was removed. Save the key for the new server.",
            );
        }
        if old.talk_shortcut != s.talk_shortcut || old.open_shortcut != s.open_shortcut {
            self.effects.push(Effect::SetShortcuts {
                talk: s.talk_shortcut,
                open: s.open_shortcut,
            });
        }
        if old.launch_at_login != s.launch_at_login {
            self.effects.push(Effect::LaunchAtLogin(s.launch_at_login));
        }
        self.ports.speech.configure(&s);
        if !s.voice_on {
            self.ports.speech.stop();
        }
        if old.show_buddy != s.show_buddy {
            self.overlay(OverlayCmd::Show { visible: s.show_buddy });
        }
        if old.companion != s.companion {
            self.overlay(OverlayCmd::Companion {
                id: s.companion.clone(),
            });
        }
        if old.text_size != s.text_size || old.font != s.font {
            self.overlay(OverlayCmd::Appearance {
                text_size: s.text_size.clone(),
                font: s.font.clone(),
            });
        }
        if old.see_heffy != s.see_heffy {
            self.overlay(OverlayCmd::VisibleToCapture { visible: s.see_heffy });
        }
        if old.follow_cursor != s.follow_cursor {
            self.overlay(OverlayCmd::Rest {
                follow: s.follow_cursor,
            });
        }
        if old.memory_enabled != s.memory_enabled && self.conn == Conn::Connected {
            let m = self.memory_context();
            self.send(Inbound::Memory(m));
        }
        if session_relevant(&old, &s) || old.disclosure_accepted != s.disclosure_accepted {
            self.brain_failures = 0;
            self.reconnect_if_running();
        }
        if s.wake_on && !old.wake_on && (self.wake_armed || s.onboarded) {
            // S24: turning it on again tries again what failed before. In
            // onboarding the voice step's Continue does this (WakeSetup).
            self.arm_wake();
        }
        // Name, sensitivity or on/off: applied on the next pass (sync_wake).
    }

    /// Lets the wake word listen (TASK-VOICE 1) and, when it is on, tries
    /// again what failed before and fetches its model if missing.
    fn arm_wake(&mut self) {
        self.wake_armed = true;
        self.view.wake.armed = true;
        if !self.settings.wake_on {
            return;
        }
        self.trace("wake_armed".into());
        self.view.wake.error = None;
        self.wake_word.refused = None;
        let m = &self.view.wake.model;
        if !m.installed && !m.checking && m.progress.is_none() && !m.removing {
            self.wake_word.auto_installed = true;
            self.install_model(WAKE_MODEL.into());
        }
    }

    /// Checks a speech-to-text choice with its saved key (TASK-VOICE 2).
    fn check_stt(&mut self, spec: String, base_url: String) {
        let spec = spec.trim().to_string();
        let base_url = base_url.trim().to_string();
        let mut view = SttCheckView {
            spec: spec.clone(),
            base_url: base_url.clone(),
            running: true,
            ..SttCheckView::default()
        };
        let env = crate::brainhost::stt_key_env(&spec);
        let probe = Settings {
            stt: spec.clone(),
            voice_local: false,
            provider: String::new(),
            decider: "local".into(),
            live_provider: String::new(),
            ..self.settings.clone()
        };
        let key = env.and_then(|e| {
            self.ports
                .keys
                .brain_keys(&probe)
                .into_iter()
                .find(|(k, v)| k == e && !v.trim().is_empty())
                .map(|(k, v)| (k, Secret::from(v)))
        });
        let custom = crate::brainhost::is_custom_stt(&spec);
        let refused = if let Err(e) = super::speech::check_args(&spec, &base_url) {
            Some(e)
        } else if key.is_none() && !custom {
            Some("Save the key first, then check it.".to_string())
        } else {
            None
        };
        if let Some(why) = refused {
            view.running = false;
            view.message = why;
            self.view.stt_check = Some(view);
            return;
        }
        self.trace(format!("stt_check:{spec}"));
        self.view.stt_check = Some(view);
        self.ports.speech_models.send(SpeechReq::Check { spec, base_url, key });
    }

    fn memory_context(&self) -> String {
        if self.settings.memory_enabled {
            self.memory.context()
        } else {
            String::new()
        }
    }

    /// `replay`: History's Replay; started as a model task, never remembered.
    pub fn ask(&mut self, text: &str, replay: bool) {
        let t = text.trim();
        if t.is_empty() {
            return;
        }
        if !self.settings.disclosure_accepted {
            self.effects.push(Effect::ShowOnboarding);
            return;
        }
        log(&format!(
            "ask ({} chars{})",
            t.chars().count(),
            if replay { ", replay" } else { "" }
        ));
        let no_think = self.cant_think().is_some();
        if no_think {
            log("ask: refused, no brain");
            self.saved_ask = Some(t.to_string());
            let c = self.cant_think().expect("just checked");
            self.show_error(&c.short);
            self.notice(c.line);
            return;
        }
        self.saved_ask = None;
        if replay {
            self.replays.push(t.to_string());
        } else if let Some(cmd) = routines::parse(t) {
            // Only typed here: the brain and a web page cannot save a routine.
            self.routine_command(&cmd);
            return;
        } else {
            self.asked.push_back(t.to_string());
            while self.asked.len() > 8 {
                self.asked.pop_front();
            }
        }
        self.send_or_queue(Inbound::Ask {
            text: t.to_string(),
            replay,
        });
    }

    /// A task the brain says the person started: was it this panel's typed
    /// request (the same text) or its last push to talk?
    fn claim(&mut self, title: &str) -> Claim {
        if let Some(i) = self.asked.iter().position(|a| a == title.trim()) {
            self.asked.remove(i);
            return Claim::Typed(title.trim().to_string());
        }
        let now = Instant::now();
        self.voice_asks
            .retain(|t| now.saturating_duration_since(*t) < VOICE_CLAIM);
        if !self.voice_asks.is_empty() {
            self.voice_asks.remove(0);
            return Claim::Voice;
        }
        Claim::No
    }

    /// The brain is gone: what this panel sent it is not answered any more.
    fn forget_asks(&mut self) {
        self.asked.clear();
        self.voice_asks.clear();
    }

    fn routine_command(&mut self, cmd: &routines::Typed) {
        let (msg, changed) = routines::apply(&mut self.routines, &self.recent_local, cmd);
        log(&format!(
            "routine command: changed {changed}, {} saved",
            self.routines.list.len()
        ));
        if changed {
            if let Err(e) = self.routines.save() {
                log(&format!("routines: not saved ({})", applog::kind(&e)));
            }
            self.send_local_routines();
        }
        self.view.answer = Some(msg);
        self.view.answer_local = true;
    }

    fn send_local_routines(&mut self) {
        // Only to the brain Heffy started: a routine is what the person did.
        if self.conn == Conn::Connected && self.brain_owned {
            let list = self.routines.list.clone();
            self.send(Inbound::LocalRoutines(list));
        }
    }

    /// `ask`'s checks for another kind of request (`Inbound::AskHeardAgain`).
    fn ask_with(&mut self, text: &str, msg: Inbound) {
        if text.trim().is_empty() || !self.settings.disclosure_accepted {
            return;
        }
        let no_think = self.cant_think().is_some();
        if no_think {
            log("ask: refused, no brain");
            self.saved_ask = Some(text.trim().to_string());
            let c = self.cant_think().expect("just checked");
            self.show_error(&c.short);
            self.notice(c.line);
            return;
        }
        self.saved_ask = None;
        self.replays.push(text.trim().to_string());
        self.send_or_queue(msg);
    }

    // ------------------------------------------------------------ microphone

    fn start_mic(&mut self, for_wake: bool) -> Result<(), String> {
        self.start_mic_in(if for_wake { MicMode::Wake } else { MicMode::Talk })
    }

    fn start_mic_in(&mut self, mode: MicMode) -> Result<(), String> {
        self.mic_gen += 1;
        let generation = self.mic_gen;
        {
            let mut r = lock(&self.route);
            r.generation = generation;
            r.buffer.clear();
        }
        let route = self.route.clone();
        let on_chunk = Box::new(move |chunk: crate::contracts::CapturedAudio| {
            let mut r = lock(&route);
            if r.generation != generation || r.muted {
                return;
            }
            match &r.tx {
                Some(tx) => {
                    let msg = match &mode {
                        MicMode::Wake => Inbound::WakeAudio(chunk),
                        MicMode::Talk => Inbound::Audio(chunk),
                        MicMode::FollowUp {
                            task_id,
                            question_id,
                            recording_id,
                        } => Inbound::FollowUpAudio {
                            task_id: *task_id,
                            question_id: question_id.clone(),
                            recording_id: recording_id.clone(),
                            audio: chunk,
                        },
                    };
                    let _ = tx.send(msg);
                }
                None if !matches!(mode, MicMode::Talk) => {} // Never replay wake or follow-up audio after reconnect.
                None => {
                    if r.buffer.len() < MAX_BUFFERED_CHUNKS {
                        r.buffer.push(chunk);
                    }
                }
            }
        });
        let (tx, wake) = (self.internal_tx.clone(), self.wake.clone());
        let on_level = Box::new(move |l: f32| {
            if tx
                .send(Internal::Mic {
                    generation,
                    msg: MicMsg::Level(l),
                })
                .is_ok()
            {
                wake();
            }
        });
        let device = self.settings.microphone_id.clone();
        self.ports.mic.start(device.as_deref(), on_chunk, on_level)
    }

    /// Stops capture; the tail chunk is delivered (to the route) before
    /// this returns, so it goes ahead of anything sent after.
    fn stop_mic(&mut self) {
        if let Err(e) = self.ports.mic.stop() {
            log(&format!("mic stop: {e}"));
        }
        self.mic_gen += 1;
        lock(&self.route).generation = self.mic_gen;
        self.view.mic_level = 0.0;
        self.overlay(OverlayCmd::MicLevel { level: 0.0 });
    }

    /// Stops capture and drops the tail chunk (026-B5 review round 2,
    /// findings 2 and 3): the generation changes before stop, so a tail the
    /// capture flushes is never routed as follow-up audio or push to talk.
    fn stop_mic_dropping_tail(&mut self) {
        self.mic_gen += 1;
        lock(&self.route).generation = self.mic_gen;
        if let Err(e) = self.ports.mic.stop() {
            log(&format!("mic stop: {e}"));
        }
        self.view.mic_level = 0.0;
        self.overlay(OverlayCmd::MicLevel { level: 0.0 });
    }

    fn on_mic(&mut self, generation: u64, msg: MicMsg) {
        if self.wake_test.mic && !(self.listening || self.live_on || self.wake_word.mic) {
            if generation == self.mic_gen {
                self.wake_test_mic(msg);
            }
            return;
        }
        if !(self.listening || self.live_on || self.wake_word.mic) {
            return;
        }
        // 026-B5: follow-up listening for the answer to a question back.
        if self.followup.as_ref().is_some_and(|f| f.mic) {
            match &msg {
                MicMsg::Level(l) => {
                    if *l >= FOLLOWUP_LEVEL
                        && let Some(f) = self.followup.as_mut()
                        && f.mic
                    {
                        f.heard = true;
                        f.last_loud = Instant::now();
                    }
                }
                MicMsg::Failed(why) => {
                    let why = why.clone();
                    self.cancel_followup("microphone");
                    log(&format!("followup: microphone failed: {why}"));
                    return;
                }
                _ => {}
            }
        }
        // Waiting for the name: the companion stays idle; problems go to the panel.
        let for_name = !(self.listening || self.live_on || self.wake_word.heard);
        if for_name {
            match msg {
                MicMsg::Level(_) => {}
                MicMsg::Opened { muted: true } => {
                    self.notice("Your microphone is muted in Windows, so Heffy cannot hear its name.");
                }
                MicMsg::Opened { .. } | MicMsg::Recovered => {}
                MicMsg::Stalled => self.notice("No sound from the microphone: Heffy cannot hear its name."),
                MicMsg::Failed(why) => {
                    log(&format!("wake: microphone failed: {why}"));
                    self.wake_word.refused = self.wake_key();
                    self.wake_word.fail = Some("microphone closed");
                    self.wake_off(true);
                    self.view.wake.error = Some(format!("The microphone stopped: {why}"));
                    self.notice("The microphone stopped, so Heffy no longer listens for its name.");
                }
            }
            return;
        }
        match msg {
            MicMsg::Level(l) => {
                if generation == self.mic_gen {
                    self.view.mic_level = l;
                    self.overlay(OverlayCmd::MicLevel { level: l });
                }
            }
            MicMsg::Opened { muted } => {
                if muted {
                    self.notice("Your microphone is muted in Windows. Unmute it to talk to Heffy.");
                }
            }
            MicMsg::Stalled => self.show_error("No sound from the microphone"),
            MicMsg::Recovered => self.buddy(BuddyState::Listening, None),
            MicMsg::Failed(why) => {
                if self.live_on {
                    self.end_live(true);
                    self.show_error("Microphone stopped: Live is off");
                } else if self.wake_word.heard {
                    self.wake_word.refused = self.wake_key();
                    self.wake_word.fail = Some("microphone closed");
                    self.wake_off(true);
                    self.show_error("Microphone stopped: no sound");
                } else {
                    self.talk_up();
                    self.show_error("Microphone stopped: no sound");
                }
                self.notice(why);
            }
        }
    }

    // 026-B5 start: follow-up listening after a question back.
    /// The microphone while the follow-up listens for the answer: the
    /// person's own speech keeps it open, then silence sends the answer,
    /// and the timer ends it after the listening window.
    fn sync_followup(&mut self) {
        let Some(f) = self.followup.clone() else { return };
        if self.conn != Conn::Connected
            || self.session.is_none()
            || self.live_on
            || self.stopped
            || self.wake_test.running()
            || self.wake_word.heard  // the wake request owns the microphone again
            || !followup_mode_ok(&self.session_mode)
        {
            self.cancel_followup("ended");
            return;
        }
        let now = Instant::now();
        // S21: never record while Windows is locked, disconnected or on the
        // secure desktop (026-B5 review, finding 5) — before the microphone
        // opens and the whole time it stays open.
        if self.ports.desk.away() {
            if f.mic || now >= f.until {
                self.cancel_followup("Windows is locked");
            }
            return;
        }
        if !f.mic {
            if self.listening {
                self.cancel_followup("the talk key took the microphone");
                return;
            }
            if self.ports.speech.speaking() {
                if now >= f.until {
                    log("followup: the question took too long to speak");
                    self.trace("followup:timeout".into());
                    self.cancel_followup("timeout");
                }
                return;
            }
            let binding = MicMode::FollowUp {
                task_id: f.task_id,
                question_id: f.question_id.clone(),
                recording_id: f.recording_id.clone(),
            };
            self.send(Inbound::FollowUpStart {
                task_id: f.task_id,
                question_id: f.question_id.clone(),
                recording_id: f.recording_id.clone(),
            });
            match self.start_mic_in(binding) {
                Ok(()) => {
                    self.listening = true;
                    self.followup = Some(FollowUp {
                        until: now + self.followup_wait,
                        mic: true,
                        heard: false,
                        last_loud: now,
                        serial: self.session_serial,
                        task_id: f.task_id,
                        question_id: f.question_id.clone(),
                        recording_id: f.recording_id.clone(),
                    });
                    self.buddy(BuddyState::Listening, None);
                    log("followup: listening");
                    self.trace("followup:listening".into());
                }
                Err(e) => {
                    log(&format!("followup: microphone unavailable: {e}"));
                    self.followup = None;
                    self.send(Inbound::FollowUpCancel {
                        task_id: f.task_id,
                        question_id: f.question_id.clone(),
                        recording_id: f.recording_id.clone(),
                        reason: Some("microphone".into()),
                    });
                }
            }
            return;
        }
        if now >= f.until {
            // 026-B5 review round 2, finding 3: the follow-up timeout is an
            // explicit cancel/discard, never an end that submits buffered PCM.
            self.cancel_followup("timeout");
        } else if f.heard && now.saturating_duration_since(f.last_loud) >= self.followup_silence {
            self.finish_followup("answered");
        }
    }

    fn start_followup(&mut self, task_id: i64, question_id: String) {
        if self.followup.is_some()
            || self.listening
            || self.live_on
            || self.stopped
            || self.wake_test.running()
            || self.wake_word.heard
            || !followup_mode_ok(&self.session_mode)
            || self.conn != Conn::Connected
            || self.session.is_none()
        {
            return;
        }
        // The wake stream's microphone is released so the answer is heard
        // without the wake word. wake.stop leaves the brain's answer window
        // alone, and follow-up audio has its own media kind (round 2).
        self.wake_off(true);
        let now = Instant::now();
        self.followup_rec_seq += 1;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let recording_id = format!("r{:x}{:x}{:x}", nanos, self.session_serial, self.followup_rec_seq);
        self.followup = Some(FollowUp {
            until: now + self.followup_wait,
            mic: false,
            heard: false,
            last_loud: now,
            serial: self.session_serial,
            task_id,
            question_id,
            recording_id,
        });
        self.followup_serial = self.session_serial;
        log("followup: waiting for the answer");
        self.trace("followup:asked".into());
        self.sync_followup();
    }

    fn finish_followup(&mut self, why: &str) {
        let Some(f) = self.followup.take() else { return };
        if !self.listening {
            return;
        }
        self.stop_mic();
        self.listening = false;
        self.send(Inbound::FollowUpEnd {
            task_id: f.task_id,
            question_id: f.question_id,
            recording_id: f.recording_id,
        });
        self.buddy(BuddyState::Thinking, None);
        log(&format!("followup: answer sent ({why})"));
        self.trace(format!("followup:{why}"));
    }

    fn cancel_followup(&mut self, why: &str) {
        let Some(f) = self.followup.take() else { return };
        if f.mic && self.listening {
            self.stop_mic_dropping_tail();
            self.listening = false;
            if self.view.buddy == BuddyState::Listening {
                self.buddy(BuddyState::Idle, None);
            }
        }
        // 026-B5 review round 2, findings 2 and 3: Stop and every other
        // cancellation send an explicit cancel/discard with the binding, not
        // an empty push-to-talk end. The brain drops its buffered PCM, its
        // early transcription and the continuation.
        if self.session_serial == f.serial {
            self.send(Inbound::FollowUpCancel {
                task_id: f.task_id,
                question_id: f.question_id,
                recording_id: f.recording_id,
                reason: Some(why.chars().take(48).collect()),
            });
        }
        log(&format!("followup: ended ({why})"));
        self.trace(format!("followup:end:{why}"));
    }
    // 026-B5 end

    /// Push to talk pressed: silence Heffy, resume after a stop, open the mic.
    pub fn talk_down(&mut self) {
        self.talk_cut = false;
        self.ports.speech.stop();
        if self.listening || self.live_on {
            return;
        }
        self.cancel_followup("the talk key took the microphone"); // 026-B5
        if self.wake_test.running() {
            // The test's microphone is the test's: what is said goes to the
            // detector only, never to a request.
            log("talk: refused, testing the name");
            self.notice(WAKE_TEST_BUSY);
            return;
        }
        if !self.settings.disclosure_accepted {
            self.effects.push(Effect::ShowOnboarding);
            return;
        }
        // No brain and none on its way: nothing is recorded and nothing says
        // Heffy listens or thinks; the pill and the panel say why at once.
        if let Some(c) = self.cant_think() {
            log("talk: refused, no brain");
            self.show_error(&c.short);
            self.notice(c.line);
            return;
        }
        if let Some(line) = self.speech_model_missing() {
            log("talk: refused, no speech model");
            self.show_error("No speech model yet");
            self.notice(line);
            return;
        }
        if matches!(self.conn, Conn::Off | Conn::Failed(_)) {
            self.connect();
        }
        // The talk key wins over the wake word: its stream ends first.
        self.wake_off(true);
        self.send(Inbound::Resume);
        match self.start_mic(false) {
            Ok(()) => {
                // The press, once the microphone really records: only this
                // may let the brain start an open while the keys are held. A
                // microphone that did not open grants nothing to outlive the key.
                self.send(Inbound::TalkStart);
                self.listening = true;
                self.buddy(BuddyState::Listening, None);
                log("talk: listening");
            }
            Err(e) => {
                self.show_error("Microphone unavailable");
                self.notice(e);
            }
        }
    }

    /// Push to talk released: the tail of the audio, then the end with the
    /// pointer (a spoken "click here" lands there). Like macOS, a short
    /// press still ends the utterance; the brain ignores an empty one.
    pub fn talk_up(&mut self) {
        if std::mem::take(&mut self.talk_cut) && !self.listening {
            // Only to the driver that lost the utterance, never queued.
            let pointer = (self.ports.cursor)();
            self.send(Inbound::AudioEnd { pointer });
            log("talk: released after the connection dropped");
            return;
        }
        if !self.listening || self.live_on {
            return;
        }
        self.stop_mic();
        self.listening = false;
        let pointer = (self.ports.cursor)();
        self.send_or_queue(Inbound::AudioEnd { pointer });
        self.voice_asks.push(Instant::now());
        if self.voice_asks.len() > 4 {
            self.voice_asks.remove(0);
        }
        self.buddy(BuddyState::Thinking, None);
        log("talk: sent");
    }

    pub fn set_live(&mut self, on: bool) {
        if on == self.live_on {
            return;
        }
        if !on {
            self.wants_live = false;
            self.end_live(true);
            return;
        }
        if self.wake_test.running() {
            log("live: refused, testing the name");
            self.notice(WAKE_TEST_BUSY);
            return;
        }
        if !self.settings.disclosure_accepted {
            self.wants_live = true;
            self.effects.push(Effect::ShowOnboarding);
            return;
        }
        if super::offline::on_this_pc(&self.settings.provider) {
            self.show_error("Heffy runs on this PC: Live is off");
            self.notice(
                "Live sends your voice to a model on the internet. Pick another brain in Settings > Models to use it.",
            );
            return;
        }
        if let Some(c) = self.cant_think() {
            log("live: refused, no brain");
            self.show_error(&c.short);
            self.notice(c.line);
            return;
        }
        if self.settings.voice_local || self.voice_local_brain {
            self.show_error("Voice stays on this computer: Live is off");
            self.notice("Live sends your voice to its model. Turn off local voice in Settings to use it.");
            return;
        }
        if self.listening {
            self.talk_up();
        }
        self.wake_off(true);
        if let Err(e) = self.start_mic(false) {
            self.show_error("Microphone unavailable");
            self.notice(e);
            return;
        }
        self.live_on = true;
        self.view.live_notice = None;
        let speak = self.settings.voice_on;
        let provider = Some(self.settings.live_provider.clone()).filter(|p| !p.trim().is_empty());
        self.send_or_queue(Inbound::LiveStart { provider, speak });
        self.buddy(BuddyState::Listening, None);
        log("live: on");
    }

    fn end_live(&mut self, notify: bool) {
        if !self.live_on {
            return;
        }
        self.live_on = false;
        self.stop_mic();
        self.pending.retain(|m| !matches!(m, Inbound::LiveStart { .. }));
        if notify {
            self.view.live_notice = None;
            self.send(Inbound::LiveStop);
        }
        self.buddy(BuddyState::Idle, None);
        log("live: off");
    }

    // ------------------------------------------------------------ test the name

    /// Why the test cannot start (or open the microphone) now, in one line.
    fn wake_test_refusal(&mut self) -> Option<&'static str> {
        Some(if !self.settings.disclosure_accepted {
            "Finish setting up Heffy first."
        } else if self.conn != Conn::Connected || self.session.is_none() {
            "Heffy is not connected to its brain."
        } else if !self.brain_owned {
            "Heffy did not start this brain, so it does not test the name with it."
        } else if !self.brain_wake_test {
            "This brain cannot test the name (it is older than this app)."
        } else if !self.view.wake.model.installed {
            "The wake word detector is not on this PC yet. Download it first."
        } else if self.wake_key().is_none() {
            "The name is not valid. Pick another one first."
        } else if self.ports.desk.away() {
            "Windows is locked."
        } else if self.listening {
            "Let go of the talk key first."
        } else if self.live_on {
            "Stop Live before testing the name."
        } else if self.wake_word.heard {
            "Heffy is hearing a request. Try again in a moment."
        } else if self.busy() {
            "Heffy is doing a task. Wait until it ends, or stop it, then test the name."
        } else {
            return None;
        })
    }

    /// The person's own click on "Test the name". Listening for the name
    /// stops for the test (its detector hears nothing of it) and comes back
    /// after it; the microphone opens only on the brain's answer.
    fn wake_test_start(&mut self, injected: bool) {
        if injected {
            // A synthetic click, the model, a page message without the
            // shell's mark: the microphone stays closed.
            log("wake test: refused, not the person's own click");
            self.trace("wake_test_refused:injected".into());
            return;
        }
        if self.wake_test.running() {
            return;
        }
        self.view.wake_test.result = None;
        self.view.wake_test.error = None;
        if let Some(why) = self.wake_test_refusal() {
            log(&format!("wake test: refused: {why}"));
            self.trace("wake_test_refused".into());
            self.view.wake_test.error = Some(why.into());
            return;
        }
        let Some((word, sens, _)) = self.wake_key() else { return };
        self.wake_off(true);
        self.ports.speech.stop();
        self.send(Inbound::WakeTestStart {
            words: vec![word.clone()],
            sensitivity: WakeSensitivity::parse(&sens).unwrap_or(WakeSensitivity::Normal),
        });
        self.wake_test = WakeTest {
            asked: Some(Instant::now()),
            word: Some(word.clone()),
            ..WakeTest::default()
        };
        let v = &mut self.view.wake_test;
        v.starting = true;
        v.word = Some(word);
        log("wake test: asked the brain");
        self.trace("wake_test_asked".into());
    }

    /// `wake.test.state`: on opens the microphone for the test (only for the
    /// name asked, from the brain Heffy started, S20); off ends it.
    fn wake_test_state(&mut self, t: WakeTestState) {
        self.trace(format!("wake_test_state:{}", t.on));
        if !self.wake_test.running() {
            log("wake test: an answer for a test not asked for, ignored");
            return;
        }
        if !t.on || t.error.is_some() {
            let error = t.error.map(|e| cap(&e, MAX_NOTICE_CHARS));
            self.wake_test_end("the brain ended it", error, true);
            return;
        }
        let ours = self.wake_test.word.as_ref().is_some_and(|name| {
            t.word
                .as_deref()
                .is_some_and(|w| w.trim().to_lowercase() == name.to_lowercase())
        });
        if !ours {
            log("wake test: an answer for a name not asked for, ignored");
            return;
        }
        if self.wake_test.mic {
            return; // said again: the microphone is already open
        }
        if let Some(why) = self.wake_test_refusal() {
            self.wake_test_end("refused at the answer", Some(why.into()), true);
            return;
        }
        if self
            .wake_test
            .asked
            .is_some_and(|a| a.elapsed() >= self.wake_answer_wait)
        {
            self.wake_test_end("late answer", Some(WAKE_TEST_NO_ANSWER.into()), true);
            return;
        }
        if let Err(e) = self.start_mic(true) {
            self.wake_test_end(
                "microphone",
                Some(cap(&format!("The microphone is not available: {e}"), MAX_NOTICE_CHARS)),
                true,
            );
            return;
        }
        let secs = t
            .seconds
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(10.0)
            .min(WAKE_TEST_MAX_S);
        self.wake_test.asked = None;
        self.wake_test.mic = true;
        self.wake_test.until = Some(Instant::now() + Duration::from_secs_f64(secs));
        let v = &mut self.view.wake_test;
        v.starting = false;
        v.on = true;
        v.word = t.word.map(|w| cap(&w, 41));
        v.seconds_left = Some(secs.ceil() as u32);
        v.level_db = None;
        v.gate_open = false;
        // The red dot, in the tray and on the companion, as for the name.
        self.overlay(OverlayCmd::Wake { on: true });
        log("wake test: listening");
    }

    /// The microphone while it is open for the test: its problems end it.
    fn wake_test_mic(&mut self, msg: MicMsg) {
        match msg {
            MicMsg::Opened { muted: true } => {
                self.notice("Your microphone is muted in Windows, so the test cannot hear you.");
            }
            MicMsg::Failed(why) => {
                log(&format!("wake test: microphone failed: {why}"));
                self.wake_test_end(
                    "microphone",
                    Some(cap(&format!("The microphone stopped: {why}"), MAX_NOTICE_CHARS)),
                    true,
                );
            }
            MicMsg::Level(_) | MicMsg::Opened { .. } | MicMsg::Stalled | MicMsg::Recovered => {}
        }
    }

    /// Each pass: the test ends by itself when the connection, the lock or
    /// the clock says so, and its countdown moves.
    fn sync_wake_test(&mut self) {
        if !self.wake_test.running() {
            return;
        }
        if self.conn != Conn::Connected || self.session.is_none() || !self.brain_wake_test {
            self.wake_test_end("disconnected", Some(WAKE_TEST_LOST.into()), false);
            return;
        }
        if self.ports.desk.away() {
            self.wake_test_end("Windows is locked", Some("Windows is locked.".into()), true);
            return;
        }
        if self
            .wake_test
            .asked
            .is_some_and(|a| a.elapsed() >= self.wake_answer_wait)
        {
            self.wake_test_end("no answer", Some(WAKE_TEST_NO_ANSWER.into()), true);
            return;
        }
        if let Some(until) = self.wake_test.until {
            let now = Instant::now();
            if now >= until + self.wake_test_margin {
                self.wake_test_end("out of time", Some(WAKE_TEST_NO_RESULT.into()), true);
                return;
            }
            self.view.wake_test.seconds_left = Some(until.saturating_duration_since(now).as_secs_f64().ceil() as u32);
        }
    }

    /// Ends the test, however it ended: the microphone closes, the brain is
    /// told (`wake.test.stop`, while the connection lives) and listening for
    /// the name comes back at the next pass if it is on (`sync_wake`).
    fn wake_test_end(&mut self, why: &str, error: Option<String>, notify: bool) {
        if !self.wake_test.running() {
            return;
        }
        let had_mic = self.wake_test.mic;
        self.wake_test = WakeTest::default();
        if had_mic {
            self.stop_mic();
            // A tail chunk never waits for a reconnect, nor for the talk key.
            let mut r = lock(&self.route);
            r.muted = false;
            r.buffer.clear();
        }
        if notify && self.conn == Conn::Connected && self.session.is_some() {
            self.send(Inbound::WakeTestStop);
        }
        let v = &mut self.view.wake_test;
        v.starting = false;
        v.on = false;
        v.seconds_left = None;
        v.level_db = None;
        v.gate_open = false;
        if error.is_some() {
            v.error = error;
        }
        if had_mic {
            let on = self.view.wake.listening;
            self.overlay(OverlayCmd::Wake { on });
        }
        log(&format!("wake test: ended ({why})"));
        self.trace(format!("wake_test_end:{why}"));
    }

    // ------------------------------------------------------------ wake word

    /// Settings as wake.start sends them; None when the name is not valid.
    fn wake_key(&self) -> Option<(String, String, u32)> {
        let word = check_wake_word(&self.settings.wake_word).ok()?;
        let sens = WakeSensitivity::parse(self.settings.wake_sensitivity.trim()).unwrap_or(WakeSensitivity::Normal);
        Some((
            word,
            sens.as_str().to_string(),
            valid_talk_idle(self.settings.talk_idle_s),
        ))
    }

    /// Listen for the name now? On, agreed to, connected, the model here,
    /// and the microphone not taken by the talk key or Live.
    fn wake_wanted(&self) -> bool {
        self.settings.wake_on
            && self.wake_armed
            && self.settings.disclosure_accepted
            && self.conn == Conn::Connected
            && self.session.is_some()
            && !self.listening
            && !self.live_on
            && !self.wake_test.running()
            && self.brain_wake
            && !self.desk_away
            && self.view.wake.model.installed
            && self
                .wake_key()
                .is_some_and(|k| self.wake_word.refused.as_ref() != Some(&k))
    }

    /// Opens, re-aims or closes the wake word stream to match the settings
    /// and the state (each pass of the UI thread), and pauses it while a
    /// reply plays so Heffy does not wake itself.
    fn sync_wake(&mut self) {
        // 026-B5 review, finding 4: while the follow-up waits for the answer
        // (even while Heffy is still speaking the question), the wake stream
        // must not take the microphone back: its own cleanup would stop the
        // follow-up's recording. It comes back when the answer window ends.
        if self.followup.is_some() {
            return;
        }
        self.wake_audio();
        // S21: not while Windows is locked, disconnected or on the secure desktop.
        self.desk_away = self.settings.wake_on && self.ports.desk.away();
        if self.view.wake.paused != self.desk_away {
            self.view.wake.paused = self.desk_away;
            log(if self.desk_away {
                "wake: paused, Windows is locked"
            } else {
                "wake: Windows is back"
            });
        }
        if self.settings.wake_on
            && self.conn == Conn::Connected
            && self.session.is_some()
            && !self.brain_wake
            && self.view.wake.error.is_none()
        {
            self.view.wake.error = Some(WAKE_UNSUPPORTED.into());
        }
        if !self.wake_wanted() {
            self.wake_off(true);
            return;
        }
        // Only the brain's talk.state closes a conversation: it keeps one open
        // while a request runs. A brain that is gone closes it in wake_off.
        let now = Instant::now();
        if self.wake_word.talk_closed_until.is_some_and(|until| now >= until) {
            self.wake_word.talk_closed_until = None;
            self.buddy(self.view.buddy, None);
        }
        let Some(key) = self.wake_key() else { return };
        if self.wake_word.mic {
            if self.wake_word.heard && !within(self.wake_word.heard_at, Instant::now(), self.wake_heard_max) {
                // GLM W5: the brain never ended this request. It ends here as
                // heard nothing: no sound report, no resume, the name listens again.
                log("wake: no wake.ended for the request after the name, dropped");
                self.wake_word.heard = false;
                self.wake_word.heard_follow = false;
                self.wake_word.heard_at = None;
                self.view.wake.heard = false;
                self.view.mic_level = 0.0;
                self.overlay(OverlayCmd::MicLevel { level: 0.0 });
                if !(self.listening || self.live_on) {
                    self.buddy(BuddyState::Idle, None);
                }
            }
            if self.wake_word.sent.as_ref() != Some(&key) && !self.wake_word.heard {
                // The replacement detector needs its own acknowledgement and timeout.
                log("wake: listening settings changed");
                self.wake_off(true);
                self.send_wake_start(&key);
                self.wake_word.asked = Some(Instant::now());
                return;
            }
            // Heffy's own voice is muted for the name and for the request
            // after it alike (S21, F10): while a line is queued, rendered or
            // played (GLM W4), and a moment after it ends.
            let now = Instant::now();
            let speaking = self.ports.speech.speaking();
            if speaking {
                self.wake_word.was_speaking = true;
            } else if std::mem::take(&mut self.wake_word.was_speaking) {
                let tail = now + SAY_TAIL;
                self.wake_word.mute_until = Some(self.wake_word.mute_until.map_or(tail, |t| t.max(tail)));
            }
            let mute = speaking || self.wake_word.mute_until.is_some_and(|t| now < t);
            self.set_wake_mute(mute);
            return;
        }
        if let Some(asked) = self.wake_word.asked {
            if self.wake_word.sent.as_ref() != Some(&key) {
                // Changed while the brain was still answering: ask for this one.
                self.send_wake_start(&key);
                self.wake_word.asked = Some(Instant::now());
            } else if asked.elapsed() >= self.wake_answer_wait {
                // S20: no answer in time closes everything.
                log("wake: the brain did not answer wake.start in time");
                self.wake_word.refused = Some(key);
                self.wake_word.fail = Some("detector did not start");
                self.wake_off(true);
                let why = "The brain did not start listening for the name in time.";
                self.view.wake.error = Some(why.into());
                self.notice(format!("Heffy cannot listen for its name: {why}"));
            }
            return;
        }
        // wake.start goes ahead of the first chunk: the brain must know the
        // stream is for its detector before any audio arrives. The
        // microphone opens only when the brain answers for this name (S20).
        self.send_wake_start(&key);
        self.wake_word.asked = Some(Instant::now());
    }

    /// The brain listens for the name it was asked for: open the microphone
    /// for it (S20). False when it cannot be opened (all closed again).
    fn open_wake_mic(&mut self) -> bool {
        // Capture can deliver its first chunk before the next controller tick.
        if self.ports.speech.speaking() {
            self.wake_word.was_speaking = true;
            self.set_wake_mute(true);
        }
        match self.start_mic(true) {
            Ok(()) => {
                self.wake_word.mic = true;
                log("wake: listening for the name");
                // S17: whether this computer plays sound, read only while
                // the wake stream is open. Without it, every request asks.
                if let Err(e) = self.ports.sound.start() {
                    log(&format!("wake: output meter: {e}"));
                }
                true
            }
            Err(e) => {
                self.set_wake_mute(false);
                self.wake_word.was_speaking = false;
                self.send(Inbound::WakeStop);
                self.wake_word.refused = self.wake_word.sent.take();
                self.wake_word.fail = Some("microphone closed");
                self.view.wake.error = Some(format!("The microphone is not available: {e}"));
                self.notice(e);
                false
            }
        }
    }

    /// S22: who gets the audio after the name, for Settings, and the speech
    /// model on this PC to offer when it goes to a cloud service.
    fn wake_audio(&mut self) {
        let (line, cloud, offer) = if !self.settings.wake_on {
            (String::new(), false, None)
        } else if self.settings.voice_local || self.voice_local_brain {
            let name = self
                .view
                .speech_models
                .iter()
                .find(|m| Some(&m.spec) == self.settings.speech_model.as_ref())
                .map_or_else(|| "the speech model".to_string(), |m| m.name.clone());
            (
                format!(
                    "After the name, what you say is turned into text on this PC ({name}). Only the text goes to your model. Before the name, nothing leaves this PC."
                ),
                false,
                None,
            )
        } else {
            let offer = self
                .view
                .speech_models
                .iter()
                .find(|m| m.installed)
                .map(|m| m.spec.clone());
            // A DeepSeek brain with no key for the picked service turns the
            // speech into text itself (speech_by_model): name DeepSeek, not
            // the service that has no key.
            let keys = &self.view.keys;
            let who = if crate::brainhost::speech_by_model(&self.settings, |env| {
                keys.iter().any(|k| k.env == env && k.set)
            }) {
                "DeepSeek, with your brain's key".to_string()
            } else {
                stt_who(&self.settings)
            };
            (
                format!(
                    "After the name, up to {} seconds of what the microphone hears are sent over the internet to {} to be turned into text, a video or a call playing nearby included. Before the name, nothing leaves this PC.",
                    WAKE_REQUEST_S, who
                ),
                true,
                offer,
            )
        };
        let w = &mut self.view.wake;
        w.audio_to = line;
        w.cloud = cloud;
        w.local_offer = offer;
    }

    /// Mutes or unmutes the wake stream for Heffy's own voice, keeping the
    /// spans so their output does not count as other sound (S17).
    fn set_wake_mute(&mut self, mute: bool) {
        let mut r = lock(&self.route);
        if r.muted == mute {
            return;
        }
        r.muted = mute;
        drop(r);
        let now = Instant::now();
        if mute {
            self.wake_word.muted.push((now, None));
            // The brain's log says when wake audio stops and comes back; this
            // line says why, so the two logs tell one story (merge 6).
            log("wake: the name's audio is held while Heffy speaks");
        } else if let Some(last) = self.wake_word.muted.last_mut()
            && last.1.is_none()
        {
            last.1 = Some(now);
            log(&format!(
                "wake: the name's audio flows again after {:.1} s",
                now.saturating_duration_since(last.0).as_secs_f64()
            ));
        }
        // Spans that ended long ago no longer matter.
        self.wake_word
            .muted
            .retain(|(_, end)| end.is_none_or(|e| now.saturating_duration_since(e) < Duration::from_secs(60)));
    }

    /// B2: tell the brain when this client listens for a spoken yes/no to an
    /// open question, the real output level meanwhile and the exact interval
    /// that verdict covers. Wait until Heffy's own question finished playing
    /// and its short tail passed; a question with no wake stream or voice is
    /// click-only (no message at all). While silent, repeat the report so the
    /// covered interval keeps reaching the latest answer audio and the brain
    /// never has to rely on a stale silent.
    fn sync_confirm_voice(&mut self) {
        let Some(c) = self.confirm.as_ref() else { return };
        if !c.voice {
            return;
        }
        let sent = c.voice_sent;
        let prev_from = c.voice_from;
        let sent_at = c.voice_sent_at;
        let id = c.id.clone();
        let now = Instant::now();
        let can = self.conn == Conn::Connected
            && self.session.is_some()
            && self.wake_word.mic
            && !self.listening
            && !self.live_on
            && !self.wake_test.running()
            && !self.wake_word.heard
            && !self.desk_away;
        let speaking = self.ports.speech.speaking();
        let mute_left = self.wake_word.mute_until.is_some_and(|t| now < t);
        let muted = lock(&self.route).muted;
        let (want, cover) = if can && !speaking && !mute_left && !muted {
            // Real output peak meter over a continuous interval since this
            // silent spell began (not the open stream): a quiet stream,
            // Heffy's own voice excluded, is silent. Keeping the same start
            // catches any sound between reports.
            let continuous = sent == Some((true, Sound::Silent));
            let from = if continuous {
                prev_from
                    .filter(|f| now.saturating_duration_since(*f) <= VOICE_COVER_MAX)
                    .unwrap_or_else(|| now.checked_sub(wakesound::NOW_WINDOW).unwrap_or(now))
            } else {
                now.checked_sub(wakesound::NOW_WINDOW).unwrap_or(now)
            };
            let readings = self.ports.sound.readings(from);
            // 026-L2-own-audio (issue #12): sounds Heffy itself plays come
            // from the speech port's own-audio timeline.
            let own = self.ports.speech.own_spans();
            let sound = wakesound::verdict(readings.as_deref(), from, now, &self.wake_word.muted, &own);
            // B2 third review: report only what the meter actually saw, not
            // `now` while the last poll may be up to MAX_GAP older.
            let measured_to = wakesound::measure_end(readings.as_deref(), from, now);
            ((true, sound), measured_to.map(|to| (from, to)))
        } else if can && sent.is_some() && (speaking || mute_left || muted) {
            // Already listening, but Heffy is speaking now (or muted): pause
            // answers until the stream is unmuted again.
            ((false, Sound::Unknown), None)
        } else if !can && sent.is_some() {
            ((false, Sound::Unknown), None)
        } else {
            return;
        };
        let changed = sent != Some(want);
        let periodic = want == (true, Sound::Silent)
            && sent_at.is_some_and(|t| now.saturating_duration_since(t) >= VOICE_REPORT_EVERY);
        if !changed && !periodic {
            return;
        }
        if let Some(c) = self.confirm.as_mut() {
            c.voice_sent = Some(want);
            c.voice_sent_at = Some(now);
            c.voice_from = if want == (true, Sound::Silent) {
                cover.map(|(from, _)| from)
            } else {
                None
            };
        }
        self.trace(format!("confirm_voice:{}:{:?}", want.0, want.1));
        self.send(Inbound::ConfirmVoice {
            id,
            ready: want.0,
            sound: want.1,
            sound_from: cover.map(|(from, _)| from),
            sound_to: cover.map(|(_, to)| to),
        });
    }

    /// The name and a request were heard: tell the brain whether this
    /// computer was playing sound meanwhile (S17).
    fn report_wake_sound(&mut self) {
        let now = Instant::now();
        let heard = self.wake_word.heard_at.take().unwrap_or(now);
        let from = heard.checked_sub(wakesound::LOOKBACK).unwrap_or(heard);
        let readings = self.ports.sound.readings(from);
        // 026-L2-own-audio (issue #12): sounds Heffy itself plays come from
        // the speech port's own-audio timeline.
        let own = self.ports.speech.own_spans();
        let sound = wakesound::verdict(readings.as_deref(), from, now, &self.wake_word.muted, &own);
        log(&format!("wake: request heard; {}", wakesound::said(sound)));
        self.trace(format!("wake_sound:{sound:?}"));
        self.wake_word.last_sound = Some(sound);
        self.send(Inbound::WakeSound(sound));
    }

    fn talk_state(&mut self, t: TalkState) {
        if !t.open {
            self.close_talk(t.reason == "silence");
            return;
        }
        if !self.wake_wanted()
            || !self.wake_word.mic
            || self.wake_word.sent != self.wake_key()
            || self.ports.desk.away()
            || self.settings.talk_idle_s == 0
        {
            return;
        }
        let idle_s = t.idle_s.min(120);
        let left_s = if t.left_s.is_finite() {
            t.left_s.clamp(0.0, f64::from(idle_s))
        } else {
            0.0
        };
        let was_open = self.wake_word.talk.is_some();
        let russian = self
            .wake_word
            .talk
            .as_ref()
            .map_or_else(|| russian_request(&self.settings, ""), |talk| talk.russian);
        self.wake_word.talk = Some(TalkOpen {
            until: Instant::now() + Duration::from_secs_f64(left_s),
            idle_s,
            russian,
        });
        self.wake_word.talk_closed_until = None;
        if !was_open {
            self.overlay(OverlayCmd::Talk { open: true });
        }
        if self.active_task.is_none() && self.confirm.is_none() {
            self.buddy(BuddyState::Listening, None);
        }
    }

    fn close_talk(&mut self, silence: bool) {
        let Some(talk) = self.wake_word.talk.take() else { return };
        self.overlay(OverlayCmd::Talk { open: false });
        if silence {
            let name = self.settings.wake_word.trim();
            let default = name.is_empty() || name.eq_ignore_ascii_case("heffy");
            let text = if talk.russian {
                let name = if default { "Хеффи" } else { name };
                format!("Больше не слушаю. Скажите «{name}».")
            } else {
                let name = if default { "Heffy" } else { name };
                format!("Stopped listening. Say {name}.")
            };
            let state = if self.active_task.is_some() {
                self.view.buddy
            } else {
                BuddyState::Idle
            };
            self.buddy(state, Some(text));
            self.wake_word.talk_closed_until = Some(Instant::now() + Duration::from_secs(3));
        } else if self.view.buddy == BuddyState::Listening && !self.wake_word.heard {
            self.buddy(BuddyState::Idle, None);
        }
    }

    /// S19: a detection must match the open stream. Follow detections may
    /// arrive after the recording, while the previous reply is still speaking.
    fn wake_detection_is_ours(&mut self, word: &str, follow: bool) -> bool {
        let Some((name, _, _)) = self.wake_word.sent.as_ref() else {
            return false;
        };
        self.wake_wanted()
            && self.wake_word.mic
            && !self.wake_word.heard
            && !self.ports.desk.away()
            && self
                .wake_key()
                .is_some_and(|k| self.wake_word.sent.as_ref() == Some(&k))
            && (if follow {
                self.wake_word.talk.is_some()
            } else {
                !lock(&self.route).muted
            })
            && word.trim().to_lowercase() == name.to_lowercase()
    }

    fn send_wake_start(&mut self, key: &(String, String, u32)) {
        let sensitivity = WakeSensitivity::parse(&key.1).unwrap_or(WakeSensitivity::Normal);
        self.send(Inbound::WakeStart {
            words: vec![key.0.clone()],
            sensitivity,
            talk_idle_s: Some(key.2),
        });
        self.wake_word.sent = Some(key.clone());
    }

    /// Closes the wake word stream (talk key, Live, off, disconnected).
    /// `notify`: tell the brain (wake.stop), which drops a request being said.
    fn wake_off(&mut self, notify: bool) {
        self.close_talk(false);
        if self.wake_word.talk_closed_until.take().is_some() {
            self.buddy(self.view.buddy, None);
        }
        if !self.wake_word.mic {
            // Asked, never opened: the brain is told to stop all the same.
            if self.wake_word.asked.take().is_some() {
                self.wake_word.sent = None;
                if notify {
                    self.send(Inbound::WakeStop);
                }
            }
            return;
        }
        self.wake_word.asked = None;
        self.stop_mic();
        self.ports.sound.stop();
        self.wake_word.mic = false;
        self.wake_word.sent = None;
        self.wake_word.mute_until = None;
        self.wake_word.was_speaking = false;
        self.wake_word.heard_at = None;
        self.wake_word.heard_follow = false;
        self.wake_word.muted.clear();
        {
            // A tail chunk held for a reconnect would reach the brain outside
            // the wake stream: it goes nowhere.
            let mut r = lock(&self.route);
            r.muted = false;
            r.buffer.clear();
        }
        if notify {
            self.send(Inbound::WakeStop);
        }
        if std::mem::take(&mut self.wake_word.heard) && !(self.listening || self.live_on) {
            self.buddy(BuddyState::Idle, None);
        }
        self.view.wake.heard = false;
        self.view.wake.listening = false;
        self.overlay(OverlayCmd::Wake { on: false });
        log("wake: stopped listening for the name");
    }

    fn wake_state(&mut self, w: heffy_client_core::protocol::WakeState) {
        self.trace(format!("wake_state:{}", w.on));
        if w.on && w.error.is_none() {
            // S20: only an answer for the name the app asked for counts.
            let ours = self.wake_word.sent.as_ref().is_some_and(|(name, _, _)| {
                w.word
                    .as_deref()
                    .is_some_and(|word| word.trim().to_lowercase() == name.to_lowercase())
            });
            if !ours {
                log("wake: an answer for a name not asked for, ignored");
                return;
            }
            if !self.wake_wanted()
                || self.wake_word.sent != self.wake_key()
                || self.ports.desk.away()
                || self
                    .wake_word
                    .asked
                    .is_some_and(|t| t.elapsed() >= self.wake_answer_wait)
            {
                return;
            }
            if self.wake_word.asked.take().is_some() && !self.wake_word.mic && !self.open_wake_mic() {
                return;
            }
            if !self.wake_word.mic {
                return; // answers a stream already closed
            }
            self.view.wake.listening = true;
            self.view.wake.heard_as = w.heard_as.unwrap_or_default();
            self.view.wake.error = None;
            self.overlay(OverlayCmd::Wake { on: true });
            return;
        }
        self.view.wake.listening = false;
        self.overlay(OverlayCmd::Wake { on: false });
        if let Some(why) = w.error {
            log(&format!("wake: refused: {}", short(&why)));
            if why.contains("not downloaded") {
                self.view.wake.model.installed = false;
            }
            self.wake_word.refused = self.wake_word.sent.clone().or_else(|| self.wake_key());
            self.wake_word.fail = Some("detector failed");
            self.wake_off(true);
            self.notice(format!("Heffy cannot listen for its name: {why}"));
            self.view.wake.error = Some(why);
        } else if self.wake_word.mic {
            // S20: the brain stopped listening unasked (it answers the app's
            // own wake.stop only once the microphone is closed): close it.
            log("wake: the brain stopped listening for the name");
            self.wake_word.refused = self.wake_word.sent.clone();
            self.wake_word.fail = Some("detector stopped");
            self.wake_off(true);
            self.view.wake.error = Some("The brain stopped listening for the name.".into());
        }
    }

    // ------------------------------------------------------------ session events

    pub fn on_session(&mut self, e: SessionEvent) {
        match e {
            SessionEvent::Connecting { attempt } => {
                if attempt > 1 {
                    self.view.brain.detail = Some(format!("Reconnecting (try {attempt})"));
                }
            }
            SessionEvent::Connected(created) => {
                log(&format!("connected: brain {}", applog::token(&created.brain)));
                self.trace("connected".into());
                self.conn = Conn::Connected;
                self.brain_failures = 0;
                self.session_id = Some(created.session.clone());
                self.voice_local_brain = created.voice_local == Some(true);
                self.brain_wake = self.brain_owned && created.wake == Some(true);
                self.brain_wake_test = self.brain_wake && created.wake_test == Some(true);
                if self.brain_wake && self.view.wake.error.as_deref() == Some(WAKE_UNSUPPORTED) {
                    self.view.wake.error = None;
                }
                self.remembered.clear();
                // A refused detector stays off across reconnects. Changing
                // the key, a model install or an explicit retry can restart it.
                self.view.brain = BrainView {
                    state: BrainState::Ready,
                    detail: if self.brain_owned {
                        self.brain_moved.clone()
                    } else {
                        Some(BRAIN_NOT_VERIFIED.into())
                    },
                };
                self.view.brain_unverified = !self.brain_owned;
                if !self.brain_owned {
                    log("connected to a brain Heffy did not start: not verified");
                }
                let tx = self.session.as_ref().map(|s| s.sender());
                let m = self.memory_context();
                self.send(Inbound::Memory(m));
                // A new brain knows none: an empty list needs no message.
                if !self.routines.list.is_empty() {
                    self.send_local_routines();
                }
                // Audio captured while connecting first, then what waited.
                {
                    let mut r = lock(&self.route);
                    if let Some(tx) = &tx {
                        for c in r.buffer.drain(..) {
                            let _ = tx.send(Inbound::Audio(c));
                        }
                    }
                    r.tx = tx;
                }
                let mut queued = std::mem::take(&mut self.pending);
                if self.live_on && self.voice_local_brain {
                    queued.retain(|m| !matches!(m, Inbound::LiveStart { .. }));
                    self.end_live(false);
                    self.notice("The brain keeps voice on this computer: Live is off.");
                } else if self.live_on && !queued.iter().any(|m| matches!(m, Inbound::LiveStart { .. })) {
                    queued.push(Inbound::LiveStart {
                        provider: Some(self.settings.live_provider.clone()),
                        speak: self.settings.voice_on,
                    });
                }
                for m in queued {
                    self.send(m);
                }
                // A typed request kept while Heffy could not think goes now.
                if let Some(text) = self.saved_ask.take() {
                    log("ask: sending the saved request");
                    self.asked.push_back(text.clone());
                    while self.asked.len() > 8 {
                        self.asked.pop_front();
                    }
                    self.send(Inbound::Ask { text, replay: false });
                }
            }
            SessionEvent::Disconnected { reason, retry_in } => {
                log(&format!("disconnected: {}", applog::kind(&reason)));
                let reason = cap(&reason, MAX_REASON_CHARS);
                self.view.brain_unverified = false;
                self.trace("disconnected".into());
                lock(&self.route).tx = None;
                self.brain_wake = false;
                self.brain_wake_test = false;
                self.wake_off(false);
                self.wake_test_end("disconnected", Some(WAKE_TEST_LOST.into()), false);
                self.forget_asks();
                if self.conn == Conn::Connected {
                    self.conn = Conn::Connecting;
                }
                self.view.brain = BrainView {
                    state: BrainState::Starting,
                    detail: Some(match retry_in {
                        Some(d) => format!(
                            "Lost the connection ({reason}). Trying again in {:.0} s.",
                            d.as_secs_f64().ceil()
                        ),
                        None => format!("Lost the connection: {reason}"),
                    }),
                };
                if self.live_on {
                    self.end_live(false);
                }
                // A request being said or thought about ended with the
                // socket: the screen says so now, not "thinking" (N1, S8).
                self.fail_pending(LOST_BRAIN);
                // The brain's side of an asked confirmation, and its task,
                // ended with the socket.
                self.drop_confirm();
                if self.active_task.take().is_some() {
                    self.rest_companion();
                }
                self.open_tasks.clear();
                self.launches.clear();
                if self.brain_owned {
                    self.ports.brain.send(BrainReq::Check);
                }
            }
            SessionEvent::Closed => {
                self.trace("closed".into());
                self.forget_asks();
                if self.session.is_some() {
                    self.close_session();
                    self.fail_pending(LOST_BRAIN);
                }
            }
            SessionEvent::Label(l) => {
                let mut state = BuddyState::from_label(&l.label);
                // The brain rests in Listening; the companion says so only
                // while the mic is open.
                if state == BuddyState::Listening
                    && !(self.listening || self.live_on || self.wake_word.heard || self.wake_word.talk.is_some())
                {
                    state = BuddyState::Idle;
                }
                self.view.label = cap(&l.label, MAX_LABEL_CHARS);
                self.buddy(state, None);
            }
            ev @ (SessionEvent::Say(_) | SessionEvent::HeffySaid(_)) => {
                // Heffy's own words only when the brain flagged them
                // (`say.local`): never by the task that happens to be active,
                // which a Live model may have started itself.
                let (text, own, kind, task_id, question_id) = match ev {
                    SessionEvent::HeffySaid(text) => (text, true, None, None, None),
                    SessionEvent::Say(s) => (s.text, false, s.kind, s.task_id, s.question_id),
                    _ => return,
                };
                self.trace("say".into());
                let t = clamp_answer(text.trim());
                if t.is_empty() {
                    return;
                }
                // 026-B5 review round 2, finding 9: the brain tags every
                // model say in the protocol as progress, question or answer.
                // The client never infers it from punctuation or the task
                // title: progress is spoken and never a Copy/Insert card; a
                // question is spoken, gets no card and opens follow-up
                // listening for the SAME task; answer is the card.
                let question_back = !own && kind == Some(SayKind::Question);
                let answer_card = own || (!question_back && kind == Some(SayKind::Answer));
                if question_back {
                    self.trace("followup:question".into());
                    self.view.answer = None;
                } else if answer_card {
                    self.trace("say:answer".into());
                    self.view.answer = Some(t.clone());
                    self.view.answer_local = own;
                } else {
                    self.trace("say:progress".into());
                    self.view.answer = None;
                }
                self.overlay(OverlayCmd::Say { text: t.clone() });
                if let Some(id) = self.active_task.clone()
                    && let Some(task) = self.tasks.get_mut(&id)
                {
                    task.answer = if question_back { None } else { Some(t.clone()) };
                }
                if self.wake_word.heard {
                    // S21: a request is being said after the name: the reply
                    // shows, but is not spoken over it (nor recorded into it).
                    log("say: shown, not spoken while a request is said");
                } else if self.settings.voice_on && !self.live_on && !self.stopped {
                    self.ports.speech.speak(&t);
                    if self.wake_word.mic {
                        self.wake_word.mute_until = Some(Instant::now() + SAY_MUTE);
                        self.set_wake_mute(true);
                    }
                }
                if question_back {
                    match (task_id, question_id) {
                        (Some(task_id), Some(question_id)) => self.start_followup(task_id, question_id),
                        _ => log("followup: question without a task and question binding ignored"),
                    }
                }
            }
            SessionEvent::Task(t) => self.task_updated(t),
            SessionEvent::Command { cmd, at, .. } => {
                self.trace(format!("command:{}", cmd.cmd_id));
                let verb = cmd.line.split_whitespace().next().unwrap_or_default();
                // A previewed command posts nothing: the mascot stays home.
                let acts = cmd.launch == Some(true) || !matches!(self.session_mode.as_str(), "dry-run" | "guide");
                if let Some([x, y]) = at {
                    self.overlay(OverlayCmd::Point { x, y });
                } else if acts
                    && matches!(
                        verb,
                        "open" | "press" | "hold" | "type" | "insert" | "scroll" | "system"
                    )
                {
                    self.overlay(OverlayCmd::Act { ripple: verb == "open" });
                }
                if verb == "clear" || cmd.line.trim() == "ink clear" {
                    self.overlay(OverlayCmd::Clear);
                }
                let now = Instant::now();
                if self.active_task.is_none() && !within(self.insert_pending, now, ACT_STUCK) {
                    self.act_seen = Some(now);
                }
                if verb == "open"
                    && let Some(id) = &self.active_task
                {
                    self.open_tasks.insert(id.clone());
                }
                self.in_flight.insert(cmd.cmd_id.clone(), now);
                self.cmd_lines.insert(cmd.cmd_id, (cmd.line, cmd.launch == Some(true)));
            }
            SessionEvent::CommandDone { cmd_id, ok, error } => {
                self.trace(format!("command_done:{cmd_id}:{ok}"));
                let (line, launch) = self.cmd_lines.remove(&cmd_id).unwrap_or_default();
                self.in_flight.remove(&cmd_id);
                if book::is_type_line(&line) && self.insert_pending.is_some() {
                    self.insert_pending = None;
                    self.notice(if !ok {
                        "Insert did not run"
                    } else if self.session_mode == "dry-run" {
                        "Dry run: planned, nothing typed"
                    } else {
                        "Inserted"
                    });
                }
                if let Some(e) = &error {
                    log(&format!("command {cmd_id} failed: {}", applog::kind(e)));
                }
                let open = line.split_whitespace().next() == Some("open");
                let launched = open
                    && launch
                    && self
                        .active_task
                        .as_ref()
                        .is_some_and(|id| self.launches.contains_key(id));
                let preview = matches!(self.session_mode.as_str(), "dry-run" | "guide") && !launched;
                // Direct launches already cue the overlay through `Opened`.
                if open && ok && !preview && !launch {
                    self.overlay(OverlayCmd::Act { ripple: true });
                }
                let russian = russian_request(
                    &self.settings,
                    self.active_task
                        .as_ref()
                        .and_then(|id| self.tasks.get(id))
                        .map_or("", |task| task.title.as_str()),
                );
                self.record_step(StepRec {
                    cmd_id,
                    words: book::words(&line, preview, ok, russian),
                    ok: Some(ok),
                    timing: None,
                });
            }
            SessionEvent::Ink { ink, mapping } => {
                if let Some(event) = ink_event(&ink, mapping.as_ref()) {
                    self.overlay(OverlayCmd::Ink { event });
                }
            }
            SessionEvent::ConfirmAsk(a) => {
                self.trace(format!("confirm_ask:{}", a.confirm_id));
                self.buddy(BuddyState::Waiting, None);
                let now = Instant::now();
                let secs = if a.seconds.is_finite() {
                    a.seconds.clamp(0.0, 3600.0)
                } else {
                    12.0
                };
                let asked = confirm_summary(&a.summary);
                let mut summary = asked.clone();
                if a.wake {
                    // "Heard: open my mail (this computer was playing sound)" (S17).
                    let sound = self.wake_word.last_sound.unwrap_or(Sound::Unknown);
                    summary = format!("{summary} ({})", wakesound::said(sound));
                }
                // B2: Heffy asks by voice as well as in the panel. A spoken
                // answer is listened for only when the brain allows it (not
                // the dangerous send/delete/pay/password ones), voice is on
                // and the wake stream is open; the question itself is spoken
                // for every confirmation.
                let voice = a.voice
                    && a.detail.as_deref().is_none_or(|d| d.is_empty())
                    && self.wake_word.mic
                    && self.settings.voice_on
                    && !self.live_on;
                if self.settings.voice_on && !self.live_on && !self.stopped && !self.wake_word.heard {
                    self.ports.speech.speak(&asked);
                    if self.wake_word.mic {
                        self.wake_word.mute_until = Some(now + SAY_MUTE);
                        self.set_wake_mute(true);
                    }
                }
                self.confirm = Some(Pending {
                    id: a.confirm_id.clone(),
                    summary: summary.clone(),
                    shown: now,
                    deadline: now + Duration::from_secs_f64(secs),
                    wake: a.wake,
                    voice,
                    voice_sent: None,
                    voice_from: None,
                    voice_sent_at: None,
                    detail: a
                        .detail
                        .as_deref()
                        .filter(|d| !d.is_empty())
                        .map(heffy_client_core::safety::detail_text),
                });
                // The whole text is only on the panel's card: the pill
                // must not take a Yes for what it does not show.
                let more = self.confirm.as_ref().is_some_and(|c| c.detail.is_some());
                self.overlay(OverlayCmd::Confirm {
                    id: a.confirm_id,
                    summary,
                    seconds: a.seconds,
                    more,
                });
            }
            SessionEvent::ConfirmDone { confirm_id, approved } => {
                self.trace(format!("confirm_done:{confirm_id}:{approved}"));
                if self.confirm.as_ref().is_some_and(|c| c.id == confirm_id) {
                    self.confirm = None;
                }
                self.overlay(OverlayCmd::ConfirmDone { id: confirm_id });
                if !approved {
                    self.apply_background_request();
                }
            }
            SessionEvent::VoiceActNow => {
                if self.brain_owned && self.view.settings_ask.is_none() && !self.stopped {
                    self.background_requested = true;
                    self.apply_background_request();
                }
            }
            SessionEvent::LiveState(l) => {
                if let Some(e) = &l.error {
                    log(&format!("live error: {}", applog::kind(e)));
                    self.show_error(e);
                    self.view.live_notice = Some(crate::contracts::live_notice(e));
                }
                if !l.on && self.live_on {
                    self.end_live(false);
                }
                if !l.on && l.error.is_none() {
                    self.view.live_notice = None;
                }
            }
            SessionEvent::LiveTranscript(t) => match t.role {
                Who::User => {
                    let text = cap(&t.text, MAX_TRANSCRIPT_CHARS);
                    self.view.transcript = Some(text.clone());
                    self.overlay(OverlayCmd::Transcript { text });
                }
                Who::Agent => self.overlay(OverlayCmd::Say {
                    text: cap(&t.text, MAX_TRANSCRIPT_CHARS),
                }),
            },
            SessionEvent::LiveActivity(a) => {
                if a.interrupted == Some(true) {
                    self.ports.speech.stop();
                }
                if a.who == Who::User && a.active && self.live_on {
                    self.buddy(BuddyState::Listening, None);
                }
            }
            SessionEvent::SafetyStarted { at, .. } => {
                if let Some([x, y]) = at {
                    self.overlay(OverlayCmd::Point { x, y });
                }
            }
            SessionEvent::SafetyFinished(s) => {
                if s.outcome == Some(heffy_client_core::protocol::SafetyOutcome::Block) {
                    let why = s.reason.unwrap_or_else(|| "Blocked for safety".into());
                    self.show_error(&why);
                }
            }
            SessionEvent::Clock(c) => {
                if let Some(t) = book::timing(&c) {
                    self.set_timing(&c.cmd_id, t);
                }
            }
            SessionEvent::Error { code, message } => {
                self.trace(format!("error:{code}"));
                log(&format!("error {}: {}", applog::token(&code), applog::kind(&message)));
                if code == "insert" || code == "bad_event" {
                    self.insert_pending = None;
                }
                let mut message = message;
                if code == "wake_stop" {
                    // A spoken stop always stops, but never quietly: a video
                    // saying it over and over shows here (S17).
                    let now = Instant::now();
                    self.wake_word
                        .stops
                        .retain(|t| now.saturating_duration_since(*t) < WAKE_STOPS_SPAN);
                    self.wake_word.stops.push(now);
                    let n = self.wake_word.stops.len();
                    if n > 1 {
                        message = format!("{message} That is {n} spoken stops in the last 10 minutes.");
                    }
                }
                self.show_error(&message);
                if code == "wake_stop" || self.active_task.is_none() {
                    self.rest_companion();
                }
                // 026-B2: an error that is true only in one mode is tracked
                // like a mode notice, so it goes when the mode changes and
                // never stays on screen for a mode that is gone. Guide never
                // acts. (`dry_run_only` is not tracked: it arrives while
                // Drive or Background is chosen and asks the person to
                // switch, so it has to stay.)
                let mode_only = match code.as_str() {
                    "guide_mode" => Some(Mode::Guide),
                    _ if message.contains("Guide mode never acts") => Some(Mode::Guide),
                    _ => None,
                };
                if let Some(m) = mode_only {
                    self.set_mode_notice_for(m, message);
                } else {
                    self.show_notice(message);
                }
                self.apply_background_request();
            }
            SessionEvent::SpeechFallback => {
                self.trace("speech_fallback".into());
                match self.speech_fallback_line() {
                    Some(line) => self.notice(line),
                    None => log("speech fallback: nothing to add"),
                }
            }
            SessionEvent::Nack { scope, .. } => {
                self.trace(format!("nack:{scope:?}"));
                if scope == NackScope::Escape && self.live_on {
                    self.end_live(true);
                }
            }
            SessionEvent::FramesHeld(why) => {
                self.trace(format!("frames_held:{}", why.is_some()));
                if let Some(old) = self.held_notice.take() {
                    self.view.notices.retain(|n| *n != old);
                }
                if let Some(why) = why {
                    log(&format!("frames held: {}", applog::kind(&why)));
                    let text = format!(
                        "Heffy is not taking screenshots: {why}. Until it can see the screen safely it refuses every click and keystroke the agent asks for; the task goes on by itself when it can, or press Stop."
                    );
                    self.held_notice = Some(text.clone());
                    self.show_notice(text);
                    self.buddy(BuddyState::Paused, Some("Screen held".into()));
                } else {
                    log("frames held: over");
                }
            }
            SessionEvent::Stopped => {
                self.trace("stopped".into());
                self.stopped = true;
                // 026-B5 review round 2, finding 2: Stop also stops the
                // answer listening at once; the microphone closes, its tail
                // chunk is dropped and an explicit cancel discards the
                // recording in the brain.
                self.cancel_followup("stopped");
                self.close_talk(false);
                self.ports.speech.stop();
                self.buddy(BuddyState::Paused, Some("Stopped".into()));
                self.rest_companion();
            }
            SessionEvent::Resumed => self.stopped = false,
            SessionEvent::WakeState(w) => self.wake_state(w),
            SessionEvent::TalkState(t) => self.talk_state(t),
            SessionEvent::WakeTestState(t) => self.wake_test_state(t),
            SessionEvent::WakeTestLevel(l) => {
                if self.wake_test.mic {
                    self.view.wake_test.level_db = Some(l.db.clamp(-120.0, 0.0));
                    self.view.wake_test.gate_open = l.open;
                }
            }
            SessionEvent::WakeTestResult(r) => {
                self.trace(format!("wake_test_result:{}", r.heard));
                if !self.wake_test.running() {
                    log("wake test: a result for a test not asked for, ignored");
                    return;
                }
                // Only words on the Settings page: a result heard starts
                // nothing (no "Heard", no task, no sound report).
                log(&format!("wake test: {}", if r.heard { "heard" } else { "not heard" }));
                self.view.wake_test.result = Some(WakeTestResultView {
                    heard: r.heard,
                    hint: cap(&r.hint, 20),
                    message: cap(&r.message, MAX_NOTICE_CHARS),
                    hint_text: r.hint_text.map(|t| cap(&t, MAX_NOTICE_CHARS)),
                    level_db: r.level_db.clamp(-120.0, 0.0),
                });
                self.wake_test_end("result", None, true);
            }
            SessionEvent::WakeDetected(d) => {
                self.trace("wake_detected".into());
                // S19: only the app's own stream counts: open, for the name it
                // sent, and not muted (the detector heard nothing while Heffy
                // spoke). Anything else is dropped.
                if !self.wake_detection_is_ours(&d.word, d.follow) {
                    log("wake: a detection the app did not listen for, dropped");
                    return;
                }
                log(&format!("wake: heard {:?}", d.word));
                // Silence Heffy and listen. A stop stays a stop: only a request
                // that passed S17's rule clears it (a silent report, a real yes).
                self.wake_word.heard = true;
                self.wake_word.heard_follow = d.follow;
                self.view.wake.heard = true;
                self.wake_word.heard_at = Some(Instant::now());
                if !d.follow {
                    self.wake_word.mute_until = None;
                    self.ports.speech.stop();
                    // The chime's span is recorded by playback (audio::own_spans).
                    if self.settings.wake_chime {
                        self.ports.speech.chime();
                    }
                }
                self.buddy(BuddyState::Listening, None);
            }
            SessionEvent::WakeEnded(e) => {
                self.trace(format!("wake_ended:{}", e.heard));
                if !self.wake_word.heard {
                    return;
                }
                self.wake_word.heard = false;
                let follow = std::mem::take(&mut self.wake_word.heard_follow);
                self.view.wake.heard = false;
                let accepted = e.heard
                    && self.wake_wanted()
                    && self.wake_word.mic
                    && self.wake_word.sent == self.wake_key()
                    && (follow || !lock(&self.route).muted)
                    && !self.ports.desk.away()
                    && within(self.wake_word.heard_at, Instant::now(), self.wake_heard_max);
                if accepted {
                    self.report_wake_sound();
                } else {
                    self.wake_word.heard_at = None;
                }
                self.view.mic_level = 0.0;
                self.overlay(OverlayCmd::MicLevel { level: 0.0 });
                self.buddy(
                    if self.wake_word.talk.is_some() {
                        BuddyState::Listening
                    } else if accepted {
                        BuddyState::Thinking
                    } else {
                        BuddyState::Idle
                    },
                    None,
                );
            }
            SessionEvent::Log(line) => log(&format!("session: {line}")),
            SessionEvent::Opened { kind, name, exe } => {
                // The launch step opened it for real (the client checked it).
                self.overlay(OverlayCmd::Act { ripple: true });
                let Some(id) = self.active_task.clone() else {
                    return;
                };
                log(&format!("launch step: opened {}", kind.as_str()));
                self.trace(format!("opened:{}", kind.as_str()));
                let exe = exe.filter(|e| {
                    !e.is_empty()
                        && e.len() <= 64
                        && e.chars().all(|c| c.is_ascii_alphanumeric() || "._-+ ".contains(c))
                });
                self.launches.insert(id, (kind, shown_name(&name), exe));
            }
        }
    }

    fn task_updated(&mut self, t: TaskUpdated) {
        let task_id = match &t.task_id {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let key = format!("{}/{}", self.session_id.as_deref().unwrap_or_default(), task_id);
        self.trace(format!("task:{}:{}", t.state, t.title));
        log(&format!(
            "task {}: {}",
            applog::token(&task_id),
            applog::token(&t.state)
        ));
        let mode = self.session_mode.clone();
        let rec = self.tasks.entry(key.clone()).or_insert_with(|| TaskRec {
            id: key.clone(),
            title: t.title.clone(),
            status: t.state.clone(),
            mode,
            started_at: now_unix(),
            started: Instant::now(),
            seconds: None,
            steps: Vec::new(),
            answer: None,
            origin: None,
            local: None,
            planned_by: None,
        });
        rec.title = t.title.clone();
        if t.origin.is_some() {
            rec.origin = t.origin.clone();
        }
        if t.local.is_some() {
            rec.local = t.local.clone();
        }
        if t.planned_by.is_some() {
            rec.planned_by = t.planned_by.clone();
        }
        rec.status = t.state.clone();
        if rec.finished() && rec.seconds.is_none() {
            rec.seconds = Some(rec.started.elapsed().as_secs_f64());
        }
        let finished = rec.finished();
        let item = rec.item();
        // A Dry-run result says what happened, with "Do it for real" for a
        // request the person made (typed, the talk key, or the wake word),
        // never for one the model added.
        let origin = rec.origin.clone();
        let ours = matches!(origin.as_deref(), Some("user" | "wake"));
        // The launch step opened it for real: that is what it says instead.
        let launched = if finished { self.launches.remove(&key) } else { None };
        let opens = self.open_tasks.contains(&key) && rec.planned_by.as_deref() == Some("builtin");
        let russian = russian_request(&self.settings, &rec.title);
        if let Some(talk) = self.wake_word.talk.as_mut() {
            talk.russian = russian;
        }
        let preview = t.state == "done"
            && matches!(rec.mode.as_str(), "dry-run" | "guide")
            && launched.is_none()
            && rec.local.as_deref() != Some("answer");
        let dry = (preview
            && ours
            && !rec.title.trim().is_empty()
            && rec.title.chars().count() <= heffy_client_core::safety::MAX_DETAIL_CHARS)
            .then(|| DryRunDone {
                task_id: key.clone(),
                title: rec.title.clone(),
                line: format!(
                    "{}\n{} {}",
                    if russian { DRY_RUN_LINE_RU } else { DRY_RUN_LINE },
                    if russian { "Запрос:" } else { "Request:" },
                    heffy_client_core::safety::detail_text(&rec.title)
                ),
                needs_app: false,
                opens,
            });
        if finished {
            self.open_tasks.remove(&key);
        }
        if t.state == "active" {
            if self.view.dry_run.as_ref().is_some_and(|d| d.task_id != key) {
                self.view.dry_run = None;
            }
            if self.view.opened.as_ref().is_some_and(|d| d.task_id != key) {
                self.view.opened = None;
                self.work_in = None;
            }
            self.active_task = Some(key.clone());
            if self.wake_word.talk.is_some() && self.view.buddy == BuddyState::Listening {
                self.buddy(BuddyState::Thinking, None);
            }
        } else if finished && self.active_task.as_deref() == Some(key.as_str()) {
            self.active_task = None;
        }
        // Memory keeps what the user asked, never model or replayed titles.
        let by_user = t.origin.as_deref().is_none_or(|o| o == "user");
        let replayed = self.replays.contains(&t.title);
        // "save last 2 as NAME" saves instant commands the person gave in
        // this panel that ran: never a model's task, a wake or MCP request,
        // a replay, nor one that typed where a password may be. The brain
        // says `origin`; the panel checks it sent the request itself.
        let claim = match self.claimed.get(&key) {
            Some(c) => c.clone(),
            None => {
                // Only the brain Heffy started is believed about who asked.
                let c = if self.brain_owned && t.origin.as_deref() == Some("user") {
                    self.claim(&t.title)
                } else {
                    Claim::No
                };
                if self.claimed.len() >= 512 {
                    self.claimed.clear();
                }
                self.claimed.insert(key.clone(), c.clone());
                c
            }
        };
        // What is kept is what this panel sent (a typed request) and the
        // finished update must still say the same: a task cannot be renamed
        // or handed to the model on its way to done.
        let step = match &claim {
            Claim::Typed(text) if t.title.trim() == text => Some(text.as_str()),
            Claim::Voice => Some(t.title.as_str()),
            _ => None,
        };
        if t.state == "done"
            && t.local.as_deref() == Some("command")
            && t.secret != Some(true)
            && t.origin.as_deref() == Some("user")
            && !replayed
            && let Some(step) = step
            && self.recent_ids.insert(key.clone())
        {
            self.recent_local.push(step);
        }
        if self.settings.memory_enabled
            && by_user
            && !replayed
            && t.state == "active"
            && t.secret != Some(true)
            && t.local.is_none()
            && self.remembered.insert(task_id)
        {
            self.memory.record(&t.title);
            let m = self.memory_context();
            self.send(Inbound::Memory(m));
        }
        self.history.upsert(item);
        self.history.mark();
        if let Some(d) = dry {
            self.dry_run_user = origin.as_deref() != Some("wake");
            self.view.dry_run = Some(d);
        }
        let mut pill = None;
        if let Some((kind, name, exe)) = launched.filter(|_| t.state == "done") {
            if let Some(rec) = self.tasks.get_mut(&key) {
                rec.mode = "direct-open".into();
                self.history.upsert(rec.item());
            }
            let button = exe
                .as_ref()
                .filter(|_| kind == OpenKind::App)
                .map(|e| format!("Work in {name} ({e}.exe)"));
            self.work_in = exe.filter(|_| button.is_some()).map(|e| (key.clone(), e));
            self.view.opened = Some(OpenedDone {
                task_id: key.clone(),
                line: opened_line(kind, &name, button.as_deref()),
                name: name.clone(),
                button,
            });
            pill = Some(cap(&format!("Opened {name}"), 40));
        }
        if finished && self.active_task.is_none() && self.wake_word.talk.is_some() && self.followup.is_none() {
            self.buddy(BuddyState::Listening, None);
        } else if t.state == "done" && self.view.buddy != BuddyState::Error && self.followup.is_none() {
            // 026-B5: keep Listening for the answer
            self.buddy(
                BuddyState::Done,
                pill.or_else(|| preview.then(|| if russian { DRY_RUN_LINE_RU } else { DRY_RUN_PILL }.into())),
            );
        }
        if finished {
            if self.active_task.is_none() {
                self.rest_companion();
            }
            self.apply_background_request();
        }
    }

    fn record_step(&mut self, step: StepRec) {
        let Some(id) = self.active_task.clone() else { return };
        let Some(task) = self.tasks.get_mut(&id) else { return };
        match task.steps.iter_mut().rev().find(|s| s.cmd_id == step.cmd_id) {
            Some(s) => {
                let timing = s.timing.take();
                *s = step;
                s.timing = timing;
            }
            None => {
                task.steps.push(step);
                // The history keeps the newest; so does the task.
                let extra = task.steps.len().saturating_sub(crate::history::MAX_STEPS);
                task.steps.drain(..extra);
            }
        }
        let item = task.item();
        self.history.upsert(item);
        self.history.mark();
    }

    fn set_timing(&mut self, cmd_id: &str, timing: String) {
        let prefix = format!("{}/", self.session_id.as_deref().unwrap_or_default());
        let found = self
            .tasks
            .values_mut()
            .filter(|t| t.id.starts_with(&prefix))
            .find_map(|t| {
                let s = t.steps.iter_mut().find(|s| s.cmd_id == cmd_id)?;
                s.timing = Some(timing.clone());
                Some(t.item())
            });
        if let Some(item) = found {
            self.history.upsert(item);
            self.history.mark();
        }
    }
}

/// A word for the trace: `draw:box`, `draw:clear`.
fn overlay_kind(cmd: &OverlayCmd) -> String {
    match cmd {
        OverlayCmd::Draw { command } => crate::overlay::draw::line_of(command)
            .and_then(|(l, _)| l.split_whitespace().next().map(str::to_lowercase))
            .unwrap_or_default(),
        OverlayCmd::Clear => "clear".into(),
        other => format!("{other:?}")
            .split([' ', '{'])
            .next()
            .unwrap_or_default()
            .to_lowercase(),
    }
}

/// `ink.draw` with its frame pixels mapped to virtual-screen pixels, for the
/// overlay (which draws it as received).
pub fn ink_event(ink: &InkDraw, mapping: Option<&Mapping>) -> Option<Value> {
    let m = mapping?;
    let mut v = serde_json::to_value(ink).ok()?;
    let sx = m.region[2] / f64::from(m.frame[0].max(1));
    let sy = m.region[3] / f64::from(m.frame[1].max(1));
    let params = v.get_mut("params")?.as_object_mut()?;
    let num = |p: &serde_json::Map<String, Value>, k: &str| p.get(k).and_then(Value::as_f64);
    // A mark far off every screen (a hostile brain) is dropped whole.
    let sane = |v: f64| v.is_finite() && v.abs() <= heffy_client_core::session::MAX_GLOBAL;
    for (kx, ky) in [("x", "y"), ("x1", "y1"), ("x2", "y2")] {
        if let (Some(x), Some(y)) = (num(params, kx), num(params, ky)) {
            let (gx, gy) = (m.region[0] + x * sx, m.region[1] + y * sy);
            if !sane(gx) || !sane(gy) {
                return None;
            }
            params.insert(kx.into(), json!(gx.round() as i64));
            params.insert(ky.into(), json!(gy.round() as i64));
        }
    }
    for (k, s) in [("w", sx), ("h", sy), ("r", sx)] {
        if let Some(val) = num(params, k) {
            if !sane(val * s) {
                return None;
            }
            params.insert(k.into(), json!((val * s).round() as i64));
        }
    }
    Some(v)
}
