//! One client session with the brain: send frames and element tables, run the
//! brain's commands through the mode gate, answer confirmations and queries.
//!
//! Defaults are the safe ones: dry-run mode (plan, post nothing), full-screen
//! capture unless the user picks Private mode, confirmations denied by a
//! client without UI, Esc twice stops everything.
//!
//! The CLI reads what happened from `said`, `labels`, `results` and `log`
//! at exit. A long-lived app sets an event sink instead
//! ([`Client::set_event_sink`]): every brain event it needs arrives there as
//! a [`SessionEvent`] while it happens, and nothing piles up in those lists.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use crate::backend::{AxAction, Backends, OpenWork, SystemWork};
use crate::lines::{self, Line};
use crate::media::{self, CapturedAudio, MediaKind};
use crate::open;
use crate::owner;
use crate::plan::{self, Mapping};
use crate::privacy::{self, CapturePlan, CaptureScope, FrameGuard, Refusal, TargetBinding};
use crate::protocol::brain::{AnswerInsert, LiveStart, LocalRoutine, LocalRoutinesSet, MemorySet, TaskAction};
use crate::protocol::*;
use crate::safety::{self, ConfirmPolicy, Decision, InputArbiter, UserEvent};
use crate::transport::{Incoming, Transport};

/// The owner proof of one connection. The app that started the brain holds
/// its owner token and computes both HMACs (core has no crypto); the session
/// sends `nonce` and `app_proof` and refuses a brain whose `owner_proof` is
/// not `expected_brain_proof`. The brain accepts a nonce once, so every
/// connection needs a fresh one.
#[derive(Clone, PartialEq, Eq)]
pub struct OwnerAuth {
    /// 32-128 ASCII letters and digits, fresh per connection.
    pub nonce: String,
    /// hex HMAC-SHA256(token, "heffy owner app\n" + nonce).
    pub app_proof: String,
    /// hex HMAC-SHA256(token, "heffy owner brain\n" + nonce).
    pub expected_brain_proof: String,
}

/// Proofs stay out of logs and debug output.
impl std::fmt::Debug for OwnerAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OwnerAuth { .. }")
    }
}

/// Equal strings in a time that does not depend on where they differ.
fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A confirmation the UI must answer (`ConfirmPolicy::Ask`).
#[derive(Debug, Clone, PartialEq)]
pub struct ConfirmAsk {
    pub confirm_id: String,
    pub cmd_id: Option<String>,
    /// What the line will do, for the confirmation pill.
    pub summary: String,
    /// Seconds before the session denies it by itself.
    pub seconds: f64,
    /// Not a command: a request heard after the wake word (S17). Asked even
    /// after a stop; a yes means the person resumes first.
    pub wake: bool,
    /// The brain allows a spoken yes or no for this question (B2). False
    /// for the most dangerous ones (send, delete, pay, password) and from
    /// older brains: click only.
    pub voice: bool,
    /// The whole text when `summary` shows it clipped (`confirm.request`
    /// `detail`, N4), as the brain sent it; the UI shows it through
    /// `safety::detail_text`.
    pub detail: Option<String>,
}

/// Task controls the app sends (`task.activate`, `task.dismiss`, `task.finish`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskOp {
    Activate,
    Dismiss,
    Finish,
}

impl TaskOp {
    fn event(self) -> &'static str {
        match self {
            TaskOp::Activate => ev::TASK_ACTIVATE,
            TaskOp::Dismiss => ev::TASK_DISMISS,
            TaskOp::Finish => ev::TASK_FINISH,
        }
    }
}

/// What the session tells a UI, in the order it happens. Points are global
/// screen points (already mapped from frame pixels), so the overlay needs no
/// frame geometry; `mapping` is there for ink and drawings that need more.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    /// The brain answered `session.create` (and proved it is the owner's
    /// brain, when the app asked).
    Connected(SessionCreated),
    /// The driver is connecting; `attempt` counts from 1 since the last success.
    Connecting {
        attempt: u32,
    },
    /// The connection is gone. `retry_in` is when the driver tries again
    /// (None: it will not, the session is over).
    Disconnected {
        reason: String,
        retry_in: Option<Duration>,
    },
    /// The driver thread ended (shutdown or a fatal start-up error).
    Closed,
    Label(LabelUpdated),
    /// The model's words with their brain-decided kind (progress, question,
    /// answer) and, for a question, the task and question they ask about.
    Say(Say),
    /// Heffy's own words (`say` with `local: true`): written on this
    /// computer with no model. Only these may be shown as Heffy's answer.
    HeffySaid(String),
    Task(TaskUpdated),
    /// A command is about to run. `at` is its target in global points.
    Command {
        cmd: WireCommand,
        at: Option<[f64; 2]>,
        mapping: Option<Mapping>,
    },
    CommandDone {
        cmd_id: String,
        ok: bool,
        error: Option<String>,
    },
    Ink {
        ink: InkDraw,
        mapping: Option<Mapping>,
    },
    /// Show the confirmation pill; answer with `Client::answer_confirm`.
    ConfirmAsk(ConfirmAsk),
    /// The request was answered (by the user, the countdown or a stop): hide the pill.
    ConfirmDone {
        confirm_id: String,
        approved: bool,
    },
    LiveState(LiveState),
    LiveTranscript(LiveTranscript),
    LiveActivity(LiveActivity),
    /// The brain's wake word detector is on or off (and why), with how it spells the name.
    WakeState(WakeState),
    /// The name was heard: show Listening; the request follows.
    WakeDetected(WakeDetected),
    /// The request after the name ended (`heard`: a transcript and task follow).
    WakeEnded(WakeEnded),
    TalkState(TalkState),
    /// A verified local voice request to switch to Background.
    VoiceActNow,
    /// "Test the name": the brain's answer to `wake.test.start` for the name
    /// this client asked for (on: open the microphone for the test).
    WakeTestState(WakeTestState),
    /// The test's meter, only while the brain said the test is on.
    WakeTestLevel(WakeTestLevel),
    /// The test's result. It starts nothing: no transcript, no task.
    WakeTestResult(WakeTestResult),
    /// The safety gate is checking a line; `at` is where it would act.
    SafetyStarted {
        event: SafetyEvent,
        at: Option<[f64; 2]>,
    },
    SafetyFinished(SafetyEvent),
    Clock(ClockReport),
    Error {
        code: String,
        message: String,
    },
    /// The brain could not turn the push to talk recording into text and
    /// says the app may help (`speech_fallback` on an `audio` error). Always
    /// sent right after the matching `Error`, which carries the words.
    SpeechFallback,
    /// Commands withdrawn because the user took over or stopped.
    Nack {
        scope: NackScope,
        cmd_ids: Vec<String>,
        released: Vec<String>,
    },
    /// Frames have been held for about 2 s (S8): why, or None once a frame
    /// went out again. Set by the driver.
    FramesHeld(Option<String>),
    /// Esc twice or Stop: nothing runs until `resume` (or a new request).
    Stopped,
    Resumed,
    /// A local diagnostic line (never sent to the brain or a model).
    Log(String),
    /// The launch step opened something for real (`WireCommand::launch`):
    /// what (`name`: the app's description, the folder or the link) and,
    /// for an app whose window came up, its program file's name (`exe`).
    Opened {
        kind: open::OpenKind,
        name: String,
        exe: Option<String>,
    },
}

/// Receives [`SessionEvent`]s on the session thread.
pub type EventSink = Box<dyn FnMut(SessionEvent)>;
/// Receives the brain's voice: PCM16 24 kHz mono (media kind 3).
pub type VoiceSink = Box<dyn FnMut(&[u8])>;

/// What a [`LineHook`] gets with a command: the mapping of its frame and, for
/// a `#N` line, the element's frame-pixel rectangle `[x, y, w, h]` from the
/// table the command names. A hook runs before the session's own mode check,
/// so it gets what that check needs: a hook line that acts on this computer
/// (the clipboard) calls [`LineContext::may_act`] first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineContext {
    pub mapping: Option<Mapping>,
    pub element: Option<[i64; 4]>,
    /// The mode this session runs in (the person's choice, not the brain's).
    pub session_mode: Mode,
    pub drive_consent: bool,
    /// Background has a target app bound.
    pub bound: bool,
}

impl LineContext {
    /// The session's mode check for a line in `cmd_mode`: Err in a dry run
    /// asked to act, in Guide, in Background with no app, in Drive without
    /// consent ([`safety::check_mode`]).
    pub fn may_act(&self, cmd_mode: Option<Mode>) -> Result<(), String> {
        safety::check_mode(self.session_mode, cmd_mode, self.drive_consent, self.bound)
    }
}

/// Lines the client handles itself (the app's `x-draw` lines). Called on the
/// session thread before the line is parsed as input; `None` leaves the
/// line to the session, `Some` is its result (`observed` or the error).
pub type LineHook = Box<dyn FnMut(&WireCommand, &LineContext) -> Option<Result<Value, String>> + Send>;

/// How a ledgered step ended: it was applied (or answered as already
/// applied), it failed with a confirmed no effect (the only failure that may
/// run again, and only with `retry`), or its outcome is uncertain (a partial
/// or ambiguous failure, an interruption, or an unknown acknowledgement).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerOutcome {
    Applied,
    Failed,
    Uncertain,
}

/// One action step the app's ledger may already know (issue #11): the parts
/// its idempotency key is made of. Only step ids bound to one command reach
/// it; moves, releases and safety cleanup never carry one and are never
/// ledgered.
#[derive(Debug, Clone)]
pub struct LedgerStep<'a> {
    /// The command as the brain sent it (`task_id`, `step_id`, `retry`).
    pub cmd: &'a WireCommand,
    /// The action kind (`click`, `type`, `copy`, ...).
    pub kind: &'static str,
    /// The action's own parameters except typed text (coordinates, keys,
    /// element number, region, open target): hashed, never stored in clear.
    pub detail: String,
    /// Typed text, hashed by the ledger and never stored in clear.
    pub text: Option<&'a str>,
    /// Private mode: the app instance input is bound to.
    pub app: Option<TargetBinding>,
    /// The display the session captures.
    pub display: u32,
    /// An element line: its table and number, with the element's own name
    /// (title or label) as the table the brain listed it in recorded it.
    /// Retained by the ledger's first reservation, not recomputed later.
    pub element: Option<(String, u32, Option<String>)>,
}

/// What the ledger hears about a command: before a side effect (its answer,
/// when there is one, replaces the run), with the result it recorded, and
/// when a task is safely retired.
#[derive(Debug)]
pub enum LedgerCall<'a> {
    Before(LedgerStep<'a>),
    After {
        cmd: &'a WireCommand,
        outcome: LedgerOutcome,
    },
    Retire(&'a str),
}

/// The app's exactly-once ledger (issue #11). `Some(result)` before a
/// command runs means "this step is already applied (or its outcome is
/// unknown): run nothing, report this instead". Only commands the brain
/// sent with both a `task_id` and a `step_id`, and that the session would
/// really act on, reach it.
pub type LedgerHook = Box<dyn FnMut(&LedgerCall<'_>) -> Option<Result<Value, String>> + Send>;

/// True when an error is a confirmed no-effect refusal (checked before
/// anything was posted), never a partial or ambiguous failure that may have
/// already acted. Anything not certain here counts as uncertain.
pub fn failure_is_no_effect(error: &str) -> bool {
    let code = error.split(':').next().unwrap_or("").trim();
    matches!(
        code,
        "bad_command"
            | "no_target_app"
            | "stale_target"
            | "no_frame_mapping"
            | "off_target_app"
            | "element_disabled"
            | "off_target_element"
            | "background_focus"
            | "ax_focus_failed"
            | "open_not_found"
            | "open_scheme_refused"
            | "open_invalid_url"
            | "open_launch_refused"
            | "clipboard_busy"
            | "ledger_storage_failed"
            | "ledger_bad_ids"
            | "ledger_conflict"
    ) || error.starts_with("scroll distance exceeds")
        || error.starts_with("drive mode was not set up")
        || error.starts_with("the X server lacks XInput")
}

/// The ledger outcome of a side effect's result.
pub fn ledger_outcome<T>(result: &Result<T, String>) -> LedgerOutcome {
    match result {
        Ok(_) => LedgerOutcome::Applied,
        Err(e) if failure_is_no_effect(e) => LedgerOutcome::Failed,
        Err(_) => LedgerOutcome::Uncertain,
    }
}

/// The memory the brain keeps at most, in characters (`memory.set`).
pub const MAX_MEMORY_CHARS: usize = 2000;
/// The longest answer the brain types (`answer.insert`).
pub const MAX_INSERT_CHARS: usize = 2000;

#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// `client` in session.create, e.g. "heffy-windows/0.2".
    pub client_name: String,
    pub mode: Mode,
    pub scope: CaptureScope,
    pub drive_consent: bool,
    pub confirm: ConfirmPolicy,
    /// `platform` in session.create (macos, windows, linux): the brain plans
    /// ctrl shortcuts on Windows and Linux. From the client name by default.
    pub platform: Option<String>,
    /// Added to [`CAPABILITIES`] in session.create. The app adds `live` and
    /// `voice.out`; the CLI adds nothing.
    pub extra_capabilities: Vec<String>,
    /// `confirmations` in session.create. None leaves it out (the brain
    /// asks); only the owner app may turn confirmations off.
    pub confirmations: Option<bool>,
    /// `app_notes` in session.create. None leaves it out (notes on).
    pub app_notes: Option<bool>,
    /// The longest an asked confirmation waits before it denies, in seconds.
    pub confirm_countdown: f64,
    /// The owner proof for the next connection (see [`OwnerAuth`]). The
    /// desktop app's driver builds it from the token it gave the brain.
    pub owner: Option<OwnerAuth>,
    /// The token the launcher started the brain with. Set (and `owner`
    /// unset): `start` computes the proofs itself (the owner module) and
    /// fails unless the brain proves the same token, so nothing is captured
    /// for a program that only holds the port.
    pub owner_token: Option<String>,
    /// Offer the one-use launcher for the person's own open requests.
    /// Only a connection with owner proof and a backend that can open.
    pub open_launch: bool,
}

impl ClientConfig {
    pub fn new(client_name: &str) -> Self {
        ClientConfig {
            client_name: client_name.to_string(),
            mode: Mode::DryRun,
            scope: CaptureScope::FullScreen { display: 1 },
            drive_consent: false,
            confirm: ConfirmPolicy::Deny,
            platform: platform_of(client_name).map(str::to_string),
            extra_capabilities: Vec::new(),
            confirmations: None,
            app_notes: None,
            confirm_countdown: 12.0,
            owner: None,
            owner_token: None,
            open_launch: false,
        }
    }
}

/// `start` with an owner token, when the brain did not prove it holds it.
pub const NOT_OURS: &str = "brain not verified: the program at the brain's address did not prove it is the brain \
     this launch started, so nothing was sent. Another program may hold the port; close Heffy and start it again";

/// The brain's close reason when it serves only the app that started it
/// (in the brain's server/__init__.py).
const OWNER_ONLY_REASON: &str = "serves only the app that started it";

/// Said instead of a bare close when another Heffy's brain holds the port.
pub const ANOTHER_HEFFY: &str = "another Heffy is running, and its brain serves only the Heffy that started it, \
     so this run sent nothing. Close that Heffy first (on Windows, the \"Heffy brain\" window on the taskbar), \
     then start Heffy again";

fn closed(reason: Option<String>) -> String {
    match reason {
        Some(r) => format!("brain closed the session: {r}"),
        None => "brain closed the session".into(),
    }
}

/// A session refused because another Heffy started the brain gets the
/// plain words; any other error stays as it is.
fn another_running(error: String) -> String {
    if error.contains(OWNER_ONLY_REASON) {
        ANOTHER_HEFFY.into()
    } else {
        error
    }
}

/// Drains the user's input since the last call (the OS monitor).
pub type UserMonitor = Box<dyn FnMut() -> Vec<UserEvent>>;

/// Global points beyond this are on no screen (the overlay's limit too).
pub const MAX_GLOBAL: f64 = 1.0e6;
const KEEP_FRAMES: usize = 16;
const KEEP_TABLES: usize = 8;

const POINTER_REFUSAL_HINT: &str =
    "Background pointer input refused. Check that the requested point is inside the target window and unobstructed.";
const KEYBOARD_REFUSAL_HINT: &str = "Background keyboard/text input refused. Check that the target window is still open and the intended field is selected.";

/// An `open` the OS is still busy with. The line stays at the head of the
/// queue; frames, the microphone and a stop go on meanwhile.
struct Opening {
    work: OpenWork,
    ledgered: bool,
    /// The launch step's open: what the person asked for.
    launch: Option<String>,
}

struct InputRefusal {
    cmd_id: String,
    hint: &'static str,
}

/// Only attribute refusals when the plan identifies exactly one input family.
fn refusal_hint(events: &[plan::PlannedEvent]) -> Option<&'static str> {
    let (mut pointer, mut keys) = (false, false);
    for e in events {
        match e {
            plan::PlannedEvent::MouseMove { .. }
            | plan::PlannedEvent::MouseDown { .. }
            | plan::PlannedEvent::MouseUp { .. }
            | plan::PlannedEvent::Scroll { .. } => pointer = true,
            plan::PlannedEvent::KeyDown { .. }
            | plan::PlannedEvent::KeyUp { .. }
            | plan::PlannedEvent::Unicode { .. } => keys = true,
            plan::PlannedEvent::Sleep { .. } => {}
        }
    }
    match (pointer, keys) {
        (true, false) => Some(POINTER_REFUSAL_HINT),
        (false, true) => Some(KEYBOARD_REFUSAL_HINT),
        _ => None,
    }
}

pub struct Client<T: Transport> {
    pub cfg: ClientConfig,
    /// The frame hold `client.state` reports (S8): reason, session time it began.
    pub frames_held: Option<(String, f64)>,
    t: T,
    b: Backends,
    started: Instant,
    ids: u64,
    pub session: Option<String>,
    seq: u32,
    frames: VecDeque<(u32, Mapping)>,
    guard: FrameGuard,
    tables: VecDeque<(String, Vec<AxElement>)>,
    last_table: Option<(Vec<AxElement>, [u32; 2])>,
    table_serial: u32,
    arbiter: InputArbiter,
    /// Commands not finished yet, the running one first.
    queue: VecDeque<WireCommand>,
    /// When the `wait` at the front of the queue is over.
    wake: Option<Instant>,
    /// This client asked the brain to listen for the name on this
    /// connection (wake.start, no wake.stop since). Wake events count only
    /// then (S19).
    wake_name: Option<String>,
    wake_listen: bool, // the brain acknowledged this name
    talk_open: bool,
    /// A detection was taken; its wake.ended is awaited.
    wake_heard: bool,
    /// When detections were taken, for the rate limit (S19).
    wake_hits: VecDeque<Instant>,
    follow_hits: VecDeque<Instant>,
    /// wake.ended {heard: true} was taken and the driver has not seen it yet.
    wake_request: bool,
    /// How many wake.ended {heard: true} this client took, ever: the driver
    /// marks each new one as waiting for a frame taken after the name.
    wake_requests: u64,
    /// The brain said in session.created that it listens for a name (S20).
    brain_wake: bool,
    /// The brain said in session.created that it takes `local_routines.set`.
    brain_local_routines: bool,
    /// ... and that it can test the name (`wake_test`).
    brain_wake_test: bool,
    /// The name this client asked the brain to test (wake.test.start, no
    /// wake.test.stop since): test events count only then.
    wake_test_name: Option<String>,
    /// The brain said the test is on for that name: test audio goes out.
    wake_test_on: bool,
    /// Results not sent yet.
    finished: Vec<CommandResult>,
    stopped: bool,
    /// The OS user-input monitor (low-level hooks on Windows), polled between
    /// brain messages and before every command, so takeover and Esc twice
    /// fire while a batch runs.
    monitor: Option<UserMonitor>,
    /// Local-only notes (never sent to the brain or a model).
    pub log: Vec<String>,
    pub said: Vec<String>,
    pub labels: Vec<String>,
    pub results: Vec<CommandResult>,
    /// Local Windows diagnostics, kept separate from the session log and wire results.
    refusals: Vec<InputRefusal>,
    /// Where events go in a long-lived app; None in the CLI.
    events: Option<EventSink>,
    voice: Option<VoiceSink>,
    /// Lines the client handles itself (see [`LineHook`]).
    line_hook: Option<LineHook>,
    /// The app's exactly-once ledger (see [`LedgerHook`]).
    ledger: Option<LedgerHook>,
    /// Highest ledger (task id, step id, its serial number, delivery
    /// attempt) received from the brain so far (issue #11). Every frame is
    /// stamped with it as `after_task` / `after_step` / `after_attempt`
    /// before its capture starts, so recovery after an uncertain step uses
    /// causal ordering and the latest delivery attempt instead of clocks.
    last_step: Option<(String, String, u64, Option<u64>)>,
    /// Asked confirmations not answered yet, with when each one denies.
    confirms: Vec<(String, Instant)>,
    /// Microphone frames have their own sequence (media kind 2).
    audio_seq: u32,
    /// The brain's last `live.state`.
    live: bool,
    /// Tasks the brain reports as active or queued (frames go on meanwhile).
    tasks: HashSet<String>,
    /// The person's own built-in task that may still send its one `system` line.
    system_task: Option<String>,
    /// Running tasks that were given that right already: once for each.
    system_granted: HashSet<String>,
    /// The `system` line at the head of the queue, being done by the OS.
    system_pending: Option<SystemWork>,
    /// The `open` at the head of the queue, being done by the OS.
    opening: Option<Opening>,
    /// One local request, then one matched active task, then one launch.
    /// Neither a task update nor a launch flag can mint this permission.
    launch_request: Option<(String, &'static str, bool)>,
    launch_task: Option<(String, String, &'static str)>,
    /// Origin, expiry, and whether local evidence permits a direct request.
    /// Wake starts with no permission until the app reports sound.
    launch_voice: Option<(&'static str, Instant, bool)>,
    /// A wake launch may open an arbitrary web address after silence or approval.
    launch_silent: bool,
    launch_heard: Option<(String, String, &'static str)>,
    talk_audio: bool,
    /// Push-to-talk recordings the app reported pressed (`begin_talk`), and
    /// the one whose keys are held now. Only that press grants a launch
    /// authority before the release (`held_grant`, the recording it belongs
    /// to); audio alone never does (it may be Live's or the wake word's).
    talk_seq: u64,
    talk_held: Option<u64>,
    held_grant: Option<u64>,
    /// `launch_task` was matched by the hold authority of this recording:
    /// its release does not take that open away.
    talk_launch: Option<u64>,
    /// Such an open kept past the release may still run until then.
    held_task_until: Option<(u64, Instant)>,
    /// `live.start` went out and no `live.state` came yet (until when it is
    /// waited for): audio now may be Live's, so it grants nothing.
    live_asked: Option<Instant>,
    /// The transport failed: the connection is gone, not just one command.
    broken: bool,
    /// The last command run (not withdrawn), and when it finished: a focus
    /// report names it (`ax_focus.after_cmd`).
    last_ran: Option<(String, Instant)>,
    /// When an app last came forward through an `open`. One report follows it
    /// even when nothing changed: the brain's next command may be for that app.
    last_opened: Option<Instant>,
    /// What the last `client.state` from [`Client::report_state`] said, and when.
    state_sent: Option<(StateKey, Instant)>,
}

/// `client.state` as compared between reports: the pointer only coarsely.
#[derive(Debug, Clone, PartialEq)]
struct StateKey {
    held: Vec<String>,
    pointer: (i64, i64),
    frontmost: Option<String>,
    focus: Option<brain::AxFocus>,
    frames_held: Option<String>,
    talk_recording: Option<u64>,
}

impl StateKey {
    fn of(s: &ClientState) -> Self {
        let coarse = |v: f64| ((v / 50.0).round() * 50.0) as i64;
        StateKey {
            held: s.held.clone(),
            pointer: (coarse(s.pointer.x), coarse(s.pointer.y)),
            frontmost: s.frontmost_app.clone(),
            focus: s.ax_focus.clone(),
            frames_held: s.frames_held.clone(),
            talk_recording: s.talk_recording,
        }
    }
}

/// The brain trusts a focus report only once it arrives a while (1.2 s)
/// after the line that may have moved focus: one more report goes out this
/// long after every command, even when nothing changed.
const FOCUS_SETTLE: Duration = Duration::from_millis(1500);

/// B2: media `ts` for audio whose capture timestamp is missing or errored.
/// Well beyond any session clock silence interval, so it cannot be covered.
const UNRELIABLE_AUDIO_TS: f64 = 1.0e12;

impl<T: Transport> Client<T> {
    pub fn new(cfg: ClientConfig, t: T, b: Backends) -> Self {
        let guard = FrameGuard::new(&cfg.scope);
        Client {
            frames_held: None,
            cfg,
            t,
            b,
            started: Instant::now(),
            ids: 0,
            session: None,
            seq: 0,
            frames: VecDeque::new(),
            guard,
            tables: VecDeque::new(),
            last_table: None,
            table_serial: 0,
            arbiter: InputArbiter::new(),
            queue: VecDeque::new(),
            wake: None,
            wake_name: None,
            wake_listen: false,
            talk_open: false,
            wake_heard: false,
            wake_hits: VecDeque::new(),
            follow_hits: VecDeque::new(),
            wake_request: false,
            wake_requests: 0,
            brain_wake: false,
            brain_local_routines: false,
            brain_wake_test: false,
            wake_test_name: None,
            wake_test_on: false,
            finished: Vec::new(),
            stopped: false,
            monitor: None,
            log: Vec::new(),
            said: Vec::new(),
            labels: Vec::new(),
            results: Vec::new(),
            refusals: Vec::new(),
            events: None,
            voice: None,
            line_hook: None,
            ledger: None,
            last_step: None,
            confirms: Vec::new(),
            audio_seq: 0,
            live: false,
            tasks: HashSet::new(),
            launch_request: None,
            launch_task: None,
            system_task: None,
            system_granted: HashSet::new(),
            system_pending: None,
            opening: None,
            launch_voice: None,
            launch_silent: false,
            launch_heard: None,
            talk_audio: false,
            talk_seq: 0,
            talk_held: None,
            held_grant: None,
            talk_launch: None,
            held_task_until: None,
            live_asked: None,
            broken: false,
            last_ran: None,
            last_opened: None,
            state_sent: None,
        }
    }

    /// Hand every [`SessionEvent`] to `sink` from now on. The CLI lists
    /// (`said`, `labels`, `results`, `log`) then stay empty, so a session
    /// that runs for days keeps no history.
    pub fn set_event_sink(&mut self, sink: EventSink) {
        self.events = Some(sink);
    }

    /// Play the brain's voice (Live with `speak`) through `sink`.
    pub fn set_voice_sink(&mut self, sink: VoiceSink) {
        self.voice = Some(sink);
    }

    /// Let `hook` answer the lines the client handles itself (drawing).
    pub fn set_line_hook(&mut self, hook: LineHook) {
        self.line_hook = Some(hook);
    }

    /// Let the app's ledger answer repeated action steps (issue #11).
    pub fn set_ledger(&mut self, ledger: LedgerHook) {
        self.ledger = Some(ledger);
    }

    /// Both ids are required for the ledger (issue #11). A dry run posts
    /// nothing and skips the ledger at each side-effect site; the launch step
    /// is the one real effect that runs with the session's DryRun config.
    fn ledger_enabled(&self, c: &WireCommand) -> bool {
        self.ledger.is_some()
            && c.step_id.as_deref().is_some_and(|s| !s.is_empty())
            && c.task_id.as_deref().is_some_and(|t| !t.is_empty())
    }

    fn ledger_element(&self, c: &WireCommand) -> Option<(String, u32, Option<String>)> {
        let r = c.element.as_ref()?;
        self.tables.iter().find(|(t, _)| *t == r.table).and_then(|(_, es)| {
            es.iter()
                .find(|e| e.n == Some(r.n))
                .map(|e| (r.table.clone(), r.n, e.title.clone().or_else(|| e.label.clone())))
        })
    }

    fn ledger_of_step<'a>(
        &self,
        c: &'a WireCommand,
        kind: &'static str,
        detail: String,
        text: Option<&'a str>,
    ) -> LedgerStep<'a> {
        LedgerStep {
            cmd: c,
            kind,
            detail,
            text,
            app: self.binding(),
            display: self.cfg.scope.display(),
            element: self.ledger_element(c),
        }
    }

    /// The ledger step of a parsed line, or None for a line that never
    /// touches the OS (moves and releases are never deduplicated: safety
    /// cleanup moves the pointer back and lets go, and repeating one must
    /// always run).
    fn ledger_step<'a>(&self, c: &'a WireCommand, line: &'a Line) -> Option<LedgerStep<'a>> {
        if !self.ledger_enabled(c) {
            return None;
        }
        let btn = |b: crate::lines::Button| match b {
            crate::lines::Button::Left => "left",
            crate::lines::Button::Right => "right",
            crate::lines::Button::Middle => "middle",
        };
        let (kind, detail, text): (&'static str, String, Option<&'a str>) = match line {
            Line::Move { .. } | Line::Release { .. } | Line::Wait { .. } | Line::NoInput { .. } | Line::System(_) => {
                return None;
            }
            Line::Click { x, y, button, count } => ("click", format!("{x} {y} {} {count}", btn(*button)), None),
            Line::Double { x, y } => ("double", format!("{x} {y}"), None),
            Line::Drag { x1, y1, x2, y2 } => ("drag", format!("{x1} {y1} {x2} {y2}"), None),
            Line::Scroll { x, y, dx, dy } => ("scroll", format!("{x} {y} {dx} {dy}"), None),
            Line::Type { text: t } => ("type", String::new(), Some(t.as_str())),
            Line::Press { keys } => ("press", keys.join("+"), None),
            Line::Hold { key } => ("hold", key.clone(), None),
            Line::PressElement { n } => ("press_element", n.to_string(), None),
            Line::TypeElement { n, text: t } => ("type_element", n.to_string(), Some(t.as_str())),
            Line::FocusElement { n } => ("focus_element", n.to_string(), None),
            Line::Open { target } => ("open", target.clone(), None),
        };
        Some(self.ledger_of_step(c, kind, detail, text))
    }

    /// The ledger step of a `copy X Y W H` line (the clipboard hook handles
    /// it before core parses input).
    fn ledger_copy<'a>(&self, c: &'a WireCommand) -> Option<LedgerStep<'a>> {
        if !self.ledger_enabled(c) {
            return None;
        }
        let mut toks = c.line.split_whitespace();
        if !toks.next()?.eq_ignore_ascii_case("copy") {
            return None;
        }
        let mut nums = [0i64; 4];
        for n in &mut nums {
            *n = toks.next()?.trim_matches(',').parse().ok()?;
        }
        let detail = format!("{} {} {} {}", nums[0], nums[1], nums[2], nums[3]);
        Some(self.ledger_of_step(c, "copy", detail, None))
    }

    fn ledger_before(&mut self, step: LedgerStep<'_>) -> Option<Result<Value, String>> {
        let h = self.ledger.as_mut()?;
        h(&LedgerCall::Before(step))
    }

    fn ledger_after(&mut self, c: &WireCommand, outcome: LedgerOutcome) {
        if let Some(h) = self.ledger.as_mut() {
            let _ = h(&LedgerCall::After { cmd: c, outcome });
        }
    }

    fn ledger_retire(&mut self, task: &str) {
        if let Some(h) = self.ledger.as_mut() {
            let _ = h(&LedgerCall::Retire(task));
        }
    }

    /// The hook's result for `c`, when it handles the line.
    fn client_line(&mut self, c: &WireCommand) -> Option<Result<Value, String>> {
        self.line_hook.as_ref()?;
        let mapping = self.mapping_for(c.frame_seq.or(c.seq));
        let element = c.element.as_ref().and_then(|r| {
            let (_, table) = self.tables.iter().find(|(t, _)| *t == r.table)?;
            let e = table.iter().find(|e| e.n == Some(r.n))?;
            Some([e.x, e.y, e.w, e.h])
        });
        let ctx = LineContext {
            mapping,
            element,
            session_mode: self.cfg.mode,
            drive_consent: self.cfg.drive_consent,
            bound: self.binding().is_some(),
        };
        self.line_hook.as_mut().and_then(|h| h(c, &ctx))
    }

    fn emit(&mut self, e: SessionEvent) {
        if let Some(sink) = self.events.as_mut() {
            sink(e);
        }
    }

    /// A local note: the log list in the CLI, a `Log` event in the app.
    fn note(&mut self, line: String) {
        if self.events.is_some() {
            self.emit(SessionEvent::Log(line));
        } else {
            self.log.push(line);
        }
    }

    /// True once the transport failed: the connection is gone. Other errors
    /// (a capture that failed, a malformed event) leave the session usable.
    pub fn link_broken(&self) -> bool {
        self.broken
    }

    /// Whether the brain reports a task that is active or queued.
    pub fn task_running(&self) -> bool {
        !self.tasks.is_empty()
    }

    /// Whether the brain's last `live.state` said Live is on.
    pub fn live_on(&self) -> bool {
        self.live
    }

    /// What the agent holds down now (for `client.state`).
    pub fn held(&self) -> Vec<String> {
        self.b.input.held()
    }

    /// Whether commands are queued or running (`client.state` waits then, as on macOS).
    pub fn busy(&self) -> bool {
        !self.queue.is_empty()
    }

    pub(crate) fn last_command_finished(&self) -> Option<Instant> {
        self.last_ran.as_ref().map(|(_, at)| *at)
    }

    pub(crate) fn last_opened(&self) -> Option<Instant> {
        self.last_opened
    }

    /// A new connection to the brain (the driver's reconnect), after
    /// [`Client::link_lost`]. Call [`Client::start`] next.
    pub fn replace_transport(&mut self, t: T) {
        self.link_lost();
        self.t = t;
        self.broken = false;
    }

    /// The connection is gone. What belonged to it goes too: its frames and
    /// tables, queued commands (never run), held input, asked confirmations
    /// (the pill is withdrawn; the brain's side ended with the socket), Live
    /// and tasks. A stop stays a stop. Safe to call more than once.
    pub fn link_lost(&mut self) {
        self.broken = true;
        self.session = None;
        self.wake_name = None;
        self.wake_listen = false;
        self.talk_open = false;
        self.wake_heard = false;
        self.wake_request = false;
        self.brain_wake = false;
        self.brain_local_routines = false;
        self.brain_wake_test = false;
        self.wake_test_name = None;
        self.wake_test_on = false;
        self.frames.clear();
        self.tables.clear();
        self.last_table = None;
        self.wake = None;
        self.queue.clear();
        self.system_pending = None;
        self.opening = None;
        self.system_task = None;
        self.finished.clear();
        let released = self.release_input();
        if !released.is_empty() {
            self.note(format!("released when the brain went away: {released:?}"));
        }
        for (confirm_id, _) in std::mem::take(&mut self.confirms) {
            self.emit(SessionEvent::ConfirmDone {
                confirm_id,
                approved: false,
            });
        }
        if self.live {
            self.live = false;
            self.emit(SessionEvent::LiveState(LiveState {
                on: false,
                provider: None,
                fps: None,
                audio_rate: None,
                error: Some("disconnected".into()),
            }));
        }
        self.tasks.clear();
        self.system_granted.clear();
        self.clear_launch();
        self.talk_audio = false;
        self.talk_held = None;
        self.live_asked = None;
        // A new session numbers its commands afresh and gets a full report.
        self.last_ran = None;
        self.last_opened = None;
        self.state_sent = None;
    }

    pub fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// A wall-clock instant on this session's `now` clock. Media headers,
    /// envelopes and command result `at` values use the same clock.
    pub fn timestamp_at(&self, at: Instant) -> f64 {
        at.saturating_duration_since(self.started).as_secs_f64()
    }

    pub fn stopped(&self) -> bool {
        self.stopped
    }

    fn send(&mut self, kind: &str, data: &impl Serialize) -> Result<(), String> {
        // After a lost link nothing goes out until a new transport: the old
        // socket may be another program that answered on the brain's port.
        if self.broken {
            return Err(NOT_CONNECTED.into());
        }
        self.ids += 1;
        let text = encode(kind, self.session.as_deref(), self.now(), self.ids, data);
        let sent = self.t.send_text(text);
        self.broken |= sent.is_err();
        sent
    }

    fn send_binary(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        if self.broken {
            return Err(NOT_CONNECTED.into());
        }
        let sent = self.t.send_binary(bytes);
        self.broken |= sent.is_err();
        sent
    }

    fn binding(&self) -> Option<TargetBinding> {
        self.cfg.scope.binding()
    }

    /// Send `session.create` and wait for `session.created`.
    pub fn start(&mut self, timeout: Duration) -> Result<SessionCreated, String> {
        let started = self.create_session(timeout);
        if started.is_err() && self.unproven() {
            // Do not retain a half-open handshake during reconnect backoff.
            self.broken = true;
            self.t.close();
        }
        started
    }

    fn create_session(&mut self, timeout: Duration) -> Result<SessionCreated, String> {
        let mut modes = vec![Mode::DryRun];
        if self.cfg.mode != Mode::DryRun {
            modes.push(self.cfg.mode);
        }
        let target_app = match &self.cfg.scope {
            CaptureScope::Private { name, .. } => Some(name.clone()),
            CaptureScope::FullScreen { .. } => None,
        };
        let mut capabilities = vec![CAPABILITIES[0].to_string()];
        if target_app.is_some() {
            capabilities.push(CAPABILITIES[1].to_string()); // element tables need a bound target
        }
        if self.b.input.can_open() {
            capabilities.push(CAP_OPEN.to_string());
            if self.launch_step() {
                capabilities.push(CAP_OPEN_LAUNCH.to_string());
                capabilities.push(CAP_OPEN_LAUNCH_DIRECT.to_string());
                capabilities.push(CAP_OPEN_LAUNCH_EARLY.to_string());
            }
        }
        if self.b.ax.names_points() {
            capabilities.push(CAP_AX_AT.to_string());
        }
        if self.b.input.can_run_system() {
            capabilities.push(CAP_SYSTEM_BASIC.to_string());
        }
        for c in &self.cfg.extra_capabilities {
            if c != CAP_SYSTEM_BASIC && !capabilities.contains(c) {
                capabilities.push(c.clone());
            }
        }
        if capabilities.iter().any(|c| c == CAP_WAKE) {
            for c in [CAP_WAKE_TALK, CAP_WAKE_TALK_STATE] {
                if !capabilities.iter().any(|have| have == c) {
                    capabilities.push(c.to_string());
                }
            }
        }
        // The launcher's token: core computes both HMACs itself (the owner
        // module), the caller only passes the token through. An OwnerAuth the
        // caller built (the desktop app's driver) still wins.
        if self.cfg.owner.is_none()
            && let Some(token) = &self.cfg.owner_token
        {
            let nonce = owner::random_hex()?;
            self.cfg.owner = Some(OwnerAuth {
                nonce: nonce.clone(),
                app_proof: owner::proof(token, owner::Role::App, &nonce),
                expected_brain_proof: owner::proof(token, owner::Role::Brain, &nonce),
            });
        }
        let from_token = self.cfg.owner_token.is_some();
        let owner = self.cfg.owner.as_ref();
        // The brain uses the first display until the frame metadata arrives.
        let mut displays = self.b.capture.displays();
        if self.cfg.platform.as_deref() == Some("windows")
            && let CaptureScope::Private { display, .. } = self.cfg.scope
            && let Some(index) = displays.iter().position(|d| d.id == display)
        {
            displays[..=index].rotate_right(1);
        }
        let create = SessionCreate {
            client: self.cfg.client_name.clone(),
            displays,
            modes,
            mode: self.cfg.mode,
            input_backend: if self.cfg.mode.posts_nothing() {
                "dry-run".into()
            } else {
                self.b.input.name().into()
            },
            target_app,
            capabilities,
            drive_consent: (self.cfg.mode == Mode::Drive).then_some(self.cfg.drive_consent),
            platform: self.cfg.platform.clone(),
            capture: None,
            confirmations: self.cfg.confirmations,
            app_notes: self.cfg.app_notes,
            owner_nonce: owner.map(|o| o.nonce.clone()),
            owner_proof: owner.map(|o| o.app_proof.clone()),
        };
        let expected = owner.map(|o| o.expected_brain_proof.clone());
        self.send(ev::SESSION_CREATE, &create)?;
        let deadline = Instant::now() + timeout;
        if expected.is_none() {
            while Instant::now() < deadline {
                let event = self.pump(deadline - Instant::now()).map_err(another_running)?;
                if let Some(BrainEvent::SessionCreated(c)) = event {
                    return Ok(c);
                }
            }
            return Err("no session.created from the brain".into());
        }
        let Some(expected) = expected else { unreachable!() };
        // Until the brain proves the token, nothing it sends is acted on:
        // only session.created is read and every other event is dropped (no
        // command runs, no element table or confirmation reply goes out), as
        // in the Mac app. A brain started with a token closes a session that
        // does not prove it; one that does not answer is no more ours.
        while Instant::now() < deadline {
            let text = match self.t.recv(deadline - Instant::now()) {
                Ok(None) | Ok(Some(Incoming::Binary(_))) => continue,
                Ok(Some(Incoming::Text(t))) => t,
                Ok(Some(Incoming::Closed)) => {
                    if from_token {
                        let why = closed(self.t.close_reason());
                        return Err(another_running(format!("{NOT_OURS} ({why})")));
                    }
                    self.broken = true;
                    self.t.close();
                    return Err("brain closed the session".into());
                }
                Err(e) => {
                    if from_token {
                        return Err(format!("{NOT_OURS} ({e})"));
                    }
                    self.broken = true;
                    return Err(e);
                }
            };
            let Ok(BrainEvent::SessionCreated(c)) = BrainEvent::parse(&text) else {
                if from_token {
                    // The launcher's brain is only asked for session.created;
                    // anything else is dropped until the proof lands.
                    continue;
                }
                // Anything else from a peer that has not proven it is our
                // brain cuts the link off (S5); none of it is acted on.
                return self.cut_off();
            };
            if !c.owner_proof.as_deref().is_some_and(|p| owner::matches(p, &expected)) {
                if from_token {
                    return Err(NOT_OURS.into());
                }
                return self.cut_off();
            }
            self.handle(&BrainEvent::SessionCreated(c.clone()))?;
            return Ok(c);
        }
        if from_token {
            return Err(format!("{NOT_OURS} (no session.created from the brain)"));
        }
        self.broken = true;
        self.t.close();
        Err("no session.created from the brain".into())
    }

    /// A typed request. It resumes a stopped session first, as on macOS:
    /// asking again is the user's way back after Esc twice.
    pub fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.resume();
        self.clear_launch();
        self.send(ev::INPUT_TEXT_APPEND, &json!({ "text": text }))?;
        if self.launch_step() && !self.live_on() {
            self.launch_request = Some((text.to_string(), "user", false));
        }
        Ok(())
    }

    /// A History replay: the brain starts it as a model task (its title may
    /// be model text) and never remembers it.
    pub fn send_replay(&mut self, text: &str) -> Result<(), String> {
        self.resume();
        self.clear_launch();
        self.send(ev::INPUT_TEXT_APPEND, &json!({ "text": text, "replay": true }))
    }

    /// Do it for real on the Dry-run result of a request heard after the
    /// name: a replay the brain starts with origin wake again.
    pub fn send_heard_replay(&mut self, text: &str) -> Result<(), String> {
        self.resume();
        self.clear_launch();
        self.send(
            ev::INPUT_TEXT_APPEND,
            &json!({ "text": text, "replay": true, "wake": true }),
        )?;
        if self.launch_step() && !self.live_on() {
            self.launch_request = Some((text.to_string(), "wake", false));
        }
        Ok(())
    }

    /// Esc twice (or Stop) is over: commands run again. Like Swift
    /// `resumeInput`, also the Esc counter starts afresh.
    pub fn resume(&mut self) {
        self.arbiter.kill.reset();
        if self.stopped {
            self.stopped = false;
            self.emit(SessionEvent::Resumed);
        }
    }

    /// The Stop button: like Esc twice. What is queued is withdrawn, held
    /// input released, asked confirmations denied, and the brain stops the
    /// task and Live (`computer.input.nack` scope escape).
    pub fn user_stop(&mut self) -> Result<(), String> {
        self.stop_all()
    }

    /// Esc twice and Stop. Stopped is said even when the brain cannot be
    /// told (the link is gone): locally everything stopped all the same.
    fn stop_all(&mut self) -> Result<(), String> {
        self.stopped = true;
        self.talk_open = false;
        self.clear_launch();
        self.talk_audio = false;
        self.talk_held = None;
        let told = self.halt(NackScope::Escape).and_then(|_| self.deny_confirms());
        if told.is_err() {
            self.confirms.clear();
        }
        self.emit(SessionEvent::Stopped);
        told
    }

    /// One microphone chunk: PCM16 24 kHz mono, media kind 2, with its own
    /// sequence. An odd trailing byte is dropped (the brain refuses odd PCM16
    /// and would throw the whole recording away).
    pub fn send_audio(&mut self, pcm: &[u8]) -> Result<(), String> {
        self.send_audio_at(&CapturedAudio::from_pcm_now(pcm.to_vec()))
    }

    /// B2: send captured PCM with the media `ts` set to the capture time of
    /// its first sample (not the later send time), so silence coverage proves
    /// the audio itself and not when it happened to leave the queue.
    pub fn send_audio_at(&mut self, audio: &CapturedAudio) -> Result<(), String> {
        let pcm = &audio.pcm[..audio.pcm.len() & !1];
        if pcm.is_empty() {
            return Ok(());
        }
        if !self.wake_listen && !self.wake_test_on && !self.live_on() && !self.live_pending() {
            if !self.talk_audio {
                // A press already cleared what came before it.
                if self.talk_held.is_none() {
                    self.clear_launch();
                }
                self.talk_audio = true;
            } else if self.held_grant.is_some()
                && self.held_grant == self.talk_held
                && let Some((_, until, _)) = self.launch_voice.as_mut()
            {
                // The hold authority lasts while the keys are held.
                *until = Instant::now() + VOICE_REQUEST_WINDOW;
            }
        }
        self.audio_seq = self.audio_seq.wrapping_add(1);
        // B2: an unreliable capture clock must not fall inside a measured
        // silent interval and approve a spoken yes. A far-future media ts
        // keeps it outside every client-clock silence cover, so the server
        // leaves the answer click-only.
        let ts = if audio.reliable {
            self.timestamp_at(audio.from)
        } else {
            UNRELIABLE_AUDIO_TS
        };
        let frame = media::encode(MediaKind::AudioIn, ts, self.audio_seq, pcm);
        self.send_binary(frame)
    }

    /// The talk keys went down (the app's push-to-talk handler, nothing
    /// else). Holding them is the same proof of intent as releasing them:
    /// the brain may start this recording's open while the person still
    /// speaks. Nothing is granted while Live is on or on its way, or while
    /// the microphone belongs to the wake word or its test.
    pub fn begin_talk(&mut self) {
        // Sound may already have come: the app reports the press once the
        // microphone records, so `talk_audio` stays as it is.
        self.clear_launch();
        self.talk_seq = self.talk_seq.wrapping_add(1);
        self.talk_held = None;
        if self.wake_listen || self.wake_test_on || self.live_on() || self.live_pending() {
            return;
        }
        self.talk_held = Some(self.talk_seq);
        if self.launch_step() || self.voice_act_now() {
            self.launch_voice = Some(("user", Instant::now() + VOICE_REQUEST_WINDOW, true));
            self.held_grant = self.talk_held;
        }
    }

    /// Live was asked for and its answer may still come.
    fn live_pending(&self) -> bool {
        self.live_asked.is_some_and(|until| Instant::now() < until)
    }

    /// The authority in `launch_voice` may be used now: a hold authority
    /// only while the keys of its own recording are still held.
    fn voice_grant_current(&self) -> bool {
        self.held_grant.is_none_or(|g| self.talk_held == Some(g))
    }

    /// Release of a recording Stop discarded: the brain gets an empty end,
    /// nothing resumes and no launch authority is granted.
    pub fn end_discarded_audio(&mut self) -> Result<(), String> {
        self.clear_launch();
        self.talk_audio = false;
        self.talk_held = None;
        self.send(ev::INPUT_AUDIO_END, &InputAudioEnd { pointer: None })
    }

    /// Push to talk released: the brain transcribes what came since the last
    /// end. `pointer` (global points) is where a spoken "click" lands.
    pub fn end_audio(&mut self, pointer: Option<Point>) -> Result<(), String> {
        self.resume();
        let talk = std::mem::take(&mut self.talk_audio);
        // An open this recording's hold already matched to its task stays.
        let held = match self.talk_launch {
            Some(id) if talk && self.talk_held == Some(id) => self.launch_task.take().map(|task| (id, task)),
            _ => None,
        };
        self.talk_held = None;
        self.clear_launch();
        self.held_task_until = held
            .as_ref()
            .map(|(id, _)| (*id, Instant::now() + VOICE_REQUEST_WINDOW));
        self.launch_task = held.map(|(_, task)| task);
        if talk && (self.launch_step() || self.voice_act_now()) && !self.live_on() && !self.live_pending() {
            self.launch_voice = Some(("user", Instant::now() + VOICE_REQUEST_WINDOW, true));
        }
        self.send(ev::INPUT_AUDIO_END, &InputAudioEnd { pointer })
    }

    /// Start a follow-up answer recording bound to one question of one task
    /// (origin follow_up). Its audio goes out as media kind 4 only, never as
    /// push-to-talk (kind 2), so a wake stop or an ordinary recording can
    /// never claim the continuation.
    pub fn start_followup(&mut self, task_id: i64, question_id: &str, recording_id: &str) -> Result<(), String> {
        self.send(
            ev::INPUT_FOLLOWUP_START,
            &InputFollowUpStart {
                origin: "follow_up".into(),
                task_id,
                question_id: question_id.to_string(),
                recording_id: recording_id.to_string(),
            },
        )
    }

    /// One follow-up answer chunk: PCM16 24 kHz mono, media kind 4.
    pub fn send_followup_audio_at(&mut self, audio: &CapturedAudio) -> Result<(), String> {
        let pcm = &audio.pcm[..audio.pcm.len() & !1];
        if pcm.is_empty() {
            return Ok(());
        }
        self.audio_seq = self.audio_seq.wrapping_add(1);
        let ts = if audio.reliable {
            self.timestamp_at(audio.from)
        } else {
            UNRELIABLE_AUDIO_TS
        };
        let frame = media::encode(MediaKind::FollowUpAudio, ts, self.audio_seq, pcm);
        self.send_binary(frame)
    }

    /// The person finished answering on silence: submit this one recording
    /// only if every part of its binding matches what the brain opened.
    pub fn end_followup(&mut self, task_id: i64, question_id: &str, recording_id: &str) -> Result<(), String> {
        self.send(
            ev::INPUT_FOLLOWUP_END,
            &InputFollowUpEnd {
                origin: "follow_up".into(),
                task_id,
                question_id: question_id.to_string(),
                recording_id: recording_id.to_string(),
            },
        )
    }

    /// Discard the follow-up recording and close the question without
    /// submitting anything (Stop, timeout, lock, no answer). Never an empty
    /// push-to-talk end.
    pub fn cancel_followup(
        &mut self,
        task_id: i64,
        question_id: &str,
        recording_id: &str,
        reason: Option<&str>,
    ) -> Result<(), String> {
        self.send(
            ev::INPUT_FOLLOWUP_CANCEL,
            &InputFollowUpCancel {
                origin: "follow_up".into(),
                task_id,
                question_id: question_id.to_string(),
                recording_id: recording_id.to_string(),
                reason: reason.map(str::to_string),
            },
        )
    }

    /// Start Live (voice and screen). `speak`: play the Live model's voice.
    pub fn start_live(&mut self, provider: Option<String>, speak: bool) -> Result<(), String> {
        self.resume();
        self.clear_launch();
        self.talk_open = false;
        self.talk_audio = false;
        self.talk_held = None;
        self.live_asked = Some(Instant::now() + LIVE_ASKED_WINDOW);
        self.send(
            ev::LIVE_START,
            &LiveStart {
                provider,
                speak: Some(speak),
            },
        )
    }

    pub fn stop_live(&mut self) -> Result<(), String> {
        self.send(ev::LIVE_STOP, &json!({}))
    }

    /// Listen for the name; the microphone chunks sent from now on go to the
    /// brain's local wake word detector until it hears it.
    /// Refused, with nothing sent, to a brain that did not say in
    /// session.created that it listens for a name (S20).
    pub fn start_wake(&mut self, wake: &WakeStart) -> Result<(), String> {
        if !self.brain_wake {
            return Err("this brain does not listen for a name".into());
        }
        self.send(ev::WAKE_START, wake)?;
        self.wake_name = wake.words.first().map(|s| s.trim().to_lowercase());
        self.wake_listen = false;
        self.talk_open = false;
        self.wake_heard = false;
        self.wake_request = false;
        Ok(())
    }

    /// A chunk from an earlier connection must never turn into talk-key or
    /// Live input: it goes out only while this connection's brain listens for
    /// the name or tests it, and never while Live is on.
    pub fn send_wake_audio(&mut self, pcm: &[u8]) -> Result<(), String> {
        self.send_wake_audio_at(&CapturedAudio::from_pcm_now(pcm.to_vec()))
    }

    pub fn send_wake_audio_at(&mut self, audio: &CapturedAudio) -> Result<(), String> {
        if (self.wake_listen || self.wake_test_on) && !self.live_on() {
            self.send_audio_at(audio)?;
        }
        Ok(())
    }

    /// "Test the name": listen for the name for a few seconds and say whether
    /// it was heard. Refused, with nothing sent, to a brain that did not say
    /// `wake` and `wake_test` in session.created (S20). The microphone opens
    /// only on this connection's `wake.test.state {on: true}`.
    pub fn start_wake_test(&mut self, test: &WakeTestStart) -> Result<(), String> {
        if self.session.is_none() || !self.brain_wake_test {
            return Err("this brain cannot test the name".into());
        }
        self.send(ev::WAKE_TEST_START, test)?;
        self.wake_test_name = test.words.first().map(|s| s.trim().to_lowercase());
        self.wake_test_on = false;
        Ok(())
    }

    /// The test is over (result, cancel, closed): no more test audio goes out.
    pub fn stop_wake_test(&mut self) -> Result<(), String> {
        self.wake_test_name = None;
        self.wake_test_on = false;
        self.send(ev::WAKE_TEST_STOP, &json!({}))
    }

    pub fn stop_wake(&mut self) -> Result<(), String> {
        self.clear_launch();
        self.wake_name = None;
        self.wake_listen = false;
        self.talk_open = false;
        self.wake_heard = false;
        self.wake_request = false;
        self.send(ev::WAKE_STOP, &json!({}))
    }

    /// True once after a request heard after the name ended on the brain's
    /// side (a wake.ended {heard: true} this client took): the app's sound
    /// report for it is sent, followed by a fresh frame. It never clears a
    /// stop by itself (S19).
    pub fn take_wake_request(&mut self) -> bool {
        let heard = std::mem::take(&mut self.wake_request);
        if heard && (self.launch_step() || self.voice_act_now()) && !self.live_on() {
            self.clear_launch();
            self.launch_voice = Some(("wake", Instant::now() + VOICE_REQUEST_WINDOW, false));
        }
        heard
    }

    /// How many requests heard after the name this client has taken
    /// (each wake.ended {heard: true}), whether or not the app reports
    /// their sound.
    pub fn wake_requests(&self) -> u64 {
        self.wake_requests
    }

    /// A wake.detected counts only from a proven brain, while this client
    /// listens for the name, and within the rate (S19).
    fn take_wake_detected(&mut self, word: &str, follow: bool, now: Instant) -> bool {
        if self.session.is_none()
            || !self.wake_listen
            || self.live_on()
            || !self
                .wake_name
                .as_ref()
                .is_some_and(|name| *name == word.trim().to_lowercase())
        {
            return false;
        }
        let rate_ok = if follow {
            self.talk_open && detection_rate_ok(&mut self.follow_hits, now, 60, Duration::ZERO)
        } else {
            wake_rate_ok(&mut self.wake_hits, now)
        };
        if !rate_ok {
            return false;
        }
        self.wake_heard = true;
        true
    }

    /// After `wake.ended {heard: true}`: whether this computer was playing
    /// sound while the name and the request were heard (S17).
    pub fn send_wake_sound(&mut self, sound: Sound) -> Result<(), String> {
        if let Some((origin, until, direct)) = self.launch_voice.as_mut()
            && *origin == "wake"
        {
            *direct = Instant::now() < *until;
            self.launch_silent = sound == Sound::Silent;
        }
        self.send(ev::WAKE_SOUND, &WakeSound { sound })
    }

    /// B2: whether this client is listening for a spoken yes/no for an open
    /// question, the real output-level verdict, and the client-clock interval
    /// over which that verdict was measured.
    pub fn send_confirm_voice(
        &mut self,
        confirm_id: &str,
        ready: bool,
        sound: Sound,
        sound_from: Option<f64>,
        sound_to: Option<f64>,
    ) -> Result<(), String> {
        self.send(
            ev::CONFIRM_VOICE,
            &ConfirmVoice {
                confirm_id: confirm_id.to_string(),
                ready,
                sound,
                sound_from,
                sound_to,
            },
        )
    }

    /// Planner context from the local memory; "" clears it on the brain.
    /// Cut to [`MAX_MEMORY_CHARS`] (the brain refuses longer).
    pub fn set_memory(&mut self, text: &str) -> Result<(), String> {
        let text: String = text.chars().take(MAX_MEMORY_CHARS).collect();
        self.send(ev::MEMORY_SET, &MemorySet { text })
    }

    /// The routines of instant commands the app saved. Not sent (and Ok) to a
    /// brain that did not say in session.created that it takes them.
    pub fn set_local_routines(&mut self, routines: &[LocalRoutine]) -> Result<(), String> {
        if !self.brain_local_routines {
            return Ok(());
        }
        self.send(
            ev::LOCAL_ROUTINES_SET,
            &LocalRoutinesSet {
                routines: routines.to_vec(),
            },
        )
    }

    /// Activate, dismiss or finish a task by the brain's id.
    pub fn task_action(&mut self, op: TaskOp, task_id: &Value) -> Result<(), String> {
        self.clear_launch();
        let task_id = match task_id {
            Value::Number(n) => n.as_i64().map(brain::TaskId::Int),
            Value::String(s) => Some(brain::TaskId::Str(s.clone())),
            _ => None,
        }
        .ok_or("task id must be a number or a string")?;
        if op == TaskOp::Activate {
            self.resume();
        }
        self.send(op.event(), &TaskAction { task_id })
    }

    /// Ask the brain to type an answer into the focused field (one `type`
    /// line through the safety gate). Whitespace is collapsed and control
    /// characters dropped, as on macOS. False when nothing is left to type.
    pub fn insert_answer(&mut self, text: &str) -> Result<bool, String> {
        self.clear_launch();
        let clean: String = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .filter(|c| !c.is_control() && !is_format_char(*c))
            .take(MAX_INSERT_CHARS)
            .collect();
        let clean = clean.trim();
        if clean.is_empty() {
            return Ok(false);
        }
        self.resume();
        self.send(ev::ANSWER_INSERT, &AnswerInsert { text: clean.into() })?;
        Ok(true)
    }

    /// The user's answer to an asked confirmation. False when it is no
    /// longer pending (answered, timed out or withdrawn): nothing is sent.
    /// A stopped session never approves.
    pub fn answer_confirm(&mut self, confirm_id: &str, ok: bool) -> Result<bool, String> {
        let Some(i) = self.confirms.iter().position(|(id, _)| id == confirm_id) else {
            return Ok(false);
        };
        let (_, deadline) = self.confirms.remove(i);
        self.reply_confirm(confirm_id.to_string(), ok && !self.stopped && Instant::now() < deadline)?;
        Ok(true)
    }

    /// Asked confirmations still waiting for the user.
    pub fn pending_confirms(&self) -> Vec<String> {
        self.confirms.iter().map(|(id, _)| id.clone()).collect()
    }

    fn reply_confirm(&mut self, confirm_id: String, approved: bool) -> Result<(), String> {
        if self.launch_heard.as_ref().is_some_and(|(id, _, _)| id == &confirm_id) {
            let (_, text, origin) = self.launch_heard.take().unwrap();
            if approved {
                self.launch_request = Some((text, origin, true));
            }
        }
        self.emit(SessionEvent::ConfirmDone {
            confirm_id: confirm_id.clone(),
            approved,
        });
        self.send(ev::CONFIRM_REPLY, &ConfirmReply { confirm_id, approved })
    }

    /// Deny every asked confirmation (a stop, the end of the task).
    fn deny_confirms(&mut self) -> Result<(), String> {
        for (id, _) in std::mem::take(&mut self.confirms) {
            self.reply_confirm(id, false)?;
        }
        Ok(())
    }

    /// Deny the asked confirmations whose countdown ran out.
    fn expire_confirms(&mut self) -> Result<(), String> {
        let now = Instant::now();
        let (due, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.confirms)
            .into_iter()
            .partition(|(_, deadline)| *deadline <= now);
        self.confirms = keep;
        for (id, _) in due {
            self.note(format!("confirmation {id} timed out: denied"));
            self.reply_confirm(id, false)?;
        }
        Ok(())
    }

    /// The mapping of frame `seq` (the newest frame without one).
    fn mapping_for(&self, seq: Option<u32>) -> Option<Mapping> {
        match seq {
            Some(s) => self.frames.iter().find(|(f, _)| *f == s).map(|(_, m)| *m),
            None => self.frames.back().map(|(_, m)| *m),
        }
    }

    /// Frame pixels to global points. A point from the brain is only a
    /// hint for the overlay: one that is not finite, or far outside any
    /// screen (|v| > [`MAX_GLOBAL`]), is dropped rather than drawn.
    pub(crate) fn to_global(m: &Mapping, x: f64, y: f64) -> Option<[f64; 2]> {
        let [w, h] = m.frame;
        if w == 0 || h == 0 || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let at = [
            m.region[0] + x * m.region[2] / w as f64,
            m.region[1] + y * m.region[3] / h as f64,
        ];
        at.iter().all(|v| v.is_finite() && v.abs() <= MAX_GLOBAL).then_some(at)
    }

    /// The sequence number of the last frame sent (U3-7: the driver's gate).
    pub fn frame_seq(&self) -> u32 {
        self.seq
    }

    /// Remember the highest ledger (step, attempt) received from the brain
    /// (issue #11), whether or not it was applied: the brain's step ids are
    /// `sN` with a serial that only grows in the session, and every delivery
    /// of a step carries an attempt number (1 for the first, going up on a
    /// retry or same-id recovery). A later attempt of the same step raises
    /// the stamp; a missing or invalid attempt is kept absent so the frame
    /// stamp never unlocks recovery (fail closed). A command without both
    /// ids (moves, releases, direct calls) leaves the stamp unchanged.
    fn note_received_steps(&mut self, cmds: &[WireCommand]) {
        for c in cmds {
            let (Some(task), Some(step)) = (c.task_id.as_deref(), c.step_id.as_deref()) else {
                continue;
            };
            if task.is_empty() || step.is_empty() {
                continue;
            }
            let Some(serial) = step
                .strip_prefix('s')
                .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|n| n.parse::<u64>().ok())
            else {
                continue;
            };
            let attempt = c.attempt.filter(|a| *a >= 1);
            let rank = (serial, attempt.unwrap_or(0));
            let higher = self
                .last_step
                .as_ref()
                .is_none_or(|(_, _, old_serial, old_attempt)| rank > (*old_serial, old_attempt.unwrap_or(0)));
            if higher {
                self.last_step = Some((task.to_string(), step.to_string(), serial, attempt));
            }
        }
    }

    /// The display a frame would show now, and what of it the scope allows.
    fn frame_plan(&mut self) -> Result<(u32, Result<CapturePlan, Refusal>), String> {
        // Live layout first (#748): bounds, windows and input must agree
        // with the OS right now, not with startup coordinates.
        self.b.capture.refresh();
        // Full screen follows the display the user works on when the
        // backend reports one; frame metadata names it, so the brain maps
        // through that display's origin.
        let display = match self.cfg.scope {
            CaptureScope::FullScreen { display } => self.b.capture.active_display().unwrap_or(display),
            CaptureScope::Private { display, .. } => display,
        };
        let bounds = self.b.capture.display_bounds(display).ok_or("unknown display")?;
        let windows = self.b.capture.windows();
        Ok((display, privacy::plan_capture(&self.cfg.scope, bounds, &windows)))
    }

    /// The name, or the next request of an open conversation, was heard, and
    /// its end was not yet: someone is speaking to Heffy.
    pub(crate) fn hearing(&self) -> bool {
        self.wake_heard
    }

    /// The person speaks to Heffy or may go on without the name.
    pub(crate) fn talking(&self) -> bool {
        self.wake_heard || self.talk_open
    }

    /// Let the backend get ready for a frame while the person still speaks
    /// ([`Capture::prepare`]). Nothing is captured or sent.
    ///
    /// [`Capture::prepare`]: crate::backend::Capture::prepare
    pub(crate) fn prepare_frame(&mut self) {
        if self.guard.tripped().is_none()
            && let Ok((_, Ok(plan))) = self.frame_plan()
        {
            self.b.capture.prepare(&plan);
        }
    }

    /// Capture and send one frame if the scope allows it, then the target's
    /// element table (Private mode). Returns whether a frame was sent.
    pub fn capture_once(&mut self) -> Result<bool, String> {
        if self.stopped || self.guard.tripped().is_some() {
            return Ok(false);
        }
        let (display, plan) = self.frame_plan()?;
        let plan = match plan {
            Ok(p) => p,
            Err(why) => {
                self.note(format!("no frame: {why:?}"));
                return Ok(false);
            }
        };
        // Commands run in this same loop, so every input acknowledged so far
        // was posted before this instant and none during the grab.
        let captured = self.now();
        // Snapshot the ledger stamp when the capture starts: the highest
        // (step, attempt) received so far, whether applied or not (issue #11).
        let after = self.last_step.as_ref().map(|(t, s, _, a)| (t.clone(), s.clone(), *a));
        let frame = self.b.capture.grab(display, &plan);
        if let Some(note) = self.b.capture.take_note() {
            self.note(note);
        }
        let frame = frame?;
        if !self.guard.allow(frame.owner, self.b.probe.as_ref()) {
            let why = format!("capture stopped: {}", self.guard.tripped().unwrap_or("guard"));
            self.note(why);
            return Ok(false);
        }
        self.seq += 1;
        let seq = self.seq;
        let size = [frame.width, frame.height];
        self.send_binary(media::encode(MediaKind::ScreenFrame, self.now(), seq, &frame.jpeg))?;
        let private = plan.keep.is_some();
        let meta = FrameMeta {
            seq,
            width: frame.width,
            height: frame.height,
            display,
            scale: frame.width as f64 / plan.region[2],
            changed_rect: None,
            region: private.then_some(plan.region),
            windows: plan.windows,
            captured: Some(captured),
            after_task: after.as_ref().map(|(t, _, _)| t.clone()),
            after_step: after.as_ref().map(|(_, s, _)| s.clone()),
            after_attempt: after.as_ref().and_then(|(_, _, a)| *a),
        };
        self.send(ev::FRAME_META, &meta)?;
        self.frames.push_back((
            seq,
            Mapping {
                region: plan.region,
                frame: size,
            },
        ));
        while self.frames.len() > KEEP_FRAMES {
            self.frames.pop_front();
        }
        if let Some(target) = self.binding() {
            self.send_table(target, seq, plan.region, size)?;
        }
        Ok(true)
    }

    fn send_table(&mut self, target: TargetBinding, seq: u32, region: [f64; 4], size: [u32; 2]) -> Result<(), String> {
        let tree = self.b.ax.tree(target, region, size)?;
        let (elements, truncated) = privacy::element_table(&tree, target, size);
        if self.last_table.as_ref() == Some(&(elements.clone(), size))
            && let Some((table, _)) = self.tables.back()
        {
            let table = table.clone();
            return self.send(
                ev::AX_ELEMENTS,
                &AxElements {
                    table,
                    frame_seq: seq,
                    frame: size,
                    elements: None,
                    truncated: None,
                    unchanged: Some(true),
                },
            );
        }
        self.table_serial += 1;
        let table = format!("t{}", self.table_serial);
        self.tables.push_back((table.clone(), elements.clone()));
        while self.tables.len() > KEEP_TABLES {
            self.tables.pop_front();
        }
        self.last_table = Some((elements.clone(), size));
        self.send(
            ev::AX_ELEMENTS,
            &AxElements {
                table,
                frame_seq: seq,
                frame: size,
                elements: Some(elements),
                truncated: truncated.then_some(true),
                unchanged: None,
            },
        )
    }

    /// Receive and handle at most one message, and carry on after a `wait`
    /// that is over. Returns early when a `wait` ends before `timeout`.
    pub fn pump(&mut self, timeout: Duration) -> Result<Option<BrainEvent>, String> {
        self.expire_confirms()?;
        let left = |t: Instant| t.saturating_duration_since(Instant::now());
        let mut timeout = self.wake.map_or(timeout, |t| timeout.min(left(t)));
        if let Some(first) = self.confirms.iter().map(|(_, d)| *d).min() {
            timeout = timeout.min(left(first));
        }
        let received = self.t.recv(timeout);
        self.broken |= received.is_err();
        let text = match received? {
            // Only when nothing has arrived: a stop already sent comes first.
            None => {
                self.expire_confirms()?;
                return self.run_queue().map(|_| None);
            }
            Some(Incoming::Binary(_)) if self.unproven() => return self.cut_off(),
            Some(Incoming::Binary(b)) => {
                self.media_in(&b);
                return Ok(None);
            }
            Some(Incoming::Closed) => {
                self.broken = true;
                return Err(closed(self.t.close_reason()));
            }

            Some(Incoming::Text(t)) => t,
        };
        let event = BrainEvent::parse(&text);
        if self.unproven() && !matches!(event, Ok(BrainEvent::SessionCreated(_))) {
            return self.cut_off();
        }
        let event = event?;
        self.handle(&event)?;
        Ok(Some(event))
    }

    /// The app started this brain (an owner is set) and no `session.created`
    /// has proven it yet: whoever answers may be another program on the port.
    fn unproven(&self) -> bool {
        self.cfg.owner.is_some() && self.session.is_none()
    }

    /// A peer that has not proven it is our brain sent something else, or a
    /// wrong proof: none of it runs, the link is closed and counts as lost
    /// (S5). The driver reconnects with a fresh nonce.
    fn cut_off<R>(&mut self) -> Result<R, String> {
        self.broken = true;
        self.t.close();
        self.emit(SessionEvent::Error {
            code: "unverified_brain".into(),
            message: UNVERIFIED_BRAIN.into(),
        });
        Err(UNVERIFIED_BRAIN.into())
    }

    /// A binary frame from the brain: the Live model's voice goes to the
    /// voice sink unless the user stopped everything.
    fn media_in(&mut self, frame: &[u8]) {
        match media::decode(frame) {
            Ok((MediaKind::VoiceOut, _, _, pcm)) => {
                if !self.stopped
                    && let Some(play) = self.voice.as_mut()
                {
                    play(pcm);
                }
            }
            Ok(_) => {}
            Err(e) => self.note(format!("bad media from the brain: {e}")),
        }
    }

    fn handle(&mut self, event: &BrainEvent) -> Result<(), String> {
        match event {
            BrainEvent::SessionCreated(c) => {
                // The brain the app started must prove it holds the owner
                // token before anything else goes out.
                if let Some(o) = &self.cfg.owner
                    && !c
                        .owner_proof
                        .as_deref()
                        .is_some_and(|p| same_secret(p, &o.expected_brain_proof))
                {
                    return self.cut_off();
                }
                self.session = Some(c.session.clone());
                self.brain_wake = c.wake == Some(true);
                self.brain_local_routines = c.local_routines == Some(true);
                self.brain_wake_test = self.brain_wake && c.wake_test == Some(true);
                self.emit(SessionEvent::Connected(c.clone()));
            }
            BrainEvent::Label(l) => {
                if matches!(l.label.as_str(), "Paused" | "Listening") {
                    // The task ended. As on macOS, what is left never runs and
                    // nothing stays held; the brain forgets its holds here too.
                    self.queue.clear();
                    self.system_pending = None;
                    self.opening = None;
                    self.system_task = None;
                    self.clear_launch();
                    self.wake = None;
                    self.release_input();
                    self.deny_confirms()?;
                }
                if self.events.is_none() {
                    self.labels.push(l.label.clone());
                }
                self.emit(SessionEvent::Label(l.clone()));
            }
            BrainEvent::Say(s) => {
                if self.events.is_none() {
                    self.said.push(s.text.clone());
                }
                self.emit(if s.local == Some(true) {
                    SessionEvent::HeffySaid(s.text.clone())
                } else {
                    SessionEvent::Say(s.clone())
                });
            }
            BrainEvent::Error(e) => {
                self.clear_launch();
                if self.events.is_none() {
                    self.log.push(format!("brain error {}: {}", e.code, e.message));
                }
                self.emit(SessionEvent::Error {
                    code: e.code.clone(),
                    message: e.message.clone(),
                });
                if e.code == "audio" && e.speech_fallback == Some(true) {
                    self.emit(SessionEvent::SpeechFallback);
                }
            }
            BrainEvent::Commands(c) => {
                self.note_received_steps(&c.cmds);
                self.queue.extend(c.cmds.iter().cloned());
                self.run_queue()?;
            }
            // A heard request is asked even after a stop: only the person's
            // own yes may start it (and clear the stop, S17/S19).
            BrainEvent::ConfirmRequest(r)
                if self.cfg.confirm == ConfirmPolicy::Ask && (!self.stopped || r.wake == Some(true)) =>
            {
                let detail = r.detail.as_deref().is_some_and(|d| !d.is_empty());
                let seconds = safety::confirm_wait_detail(r.countdown_s, self.cfg.confirm_countdown, detail);
                let deadline = Instant::now() + Duration::from_secs_f64(seconds);
                self.confirms.retain(|(id, _)| *id != r.confirm_id);
                self.confirms.push((r.confirm_id.clone(), deadline));
                if self.launch_heard.as_ref().is_some_and(|(id, _, _)| id == &r.confirm_id) {
                    self.launch_heard = None;
                }
                if r.wake == Some(true) && r.cmd_id.is_none() {
                    if let Some((origin, until, _)) = self.launch_voice.take() {
                        if let Some(text) = r
                            .summary
                            .strip_prefix("Heard: ")
                            .filter(|_| r.detail.is_none() && Instant::now() < until)
                        {
                            self.launch_heard = Some((r.confirm_id.clone(), text.to_string(), origin));
                        }
                    }
                }
                self.emit(SessionEvent::ConfirmAsk(ConfirmAsk {
                    confirm_id: r.confirm_id.clone(),
                    cmd_id: r.cmd_id.clone(),
                    summary: r.summary.clone(),
                    seconds,
                    wake: r.wake == Some(true),
                    voice: r.voice == Some(true),
                    detail: r.detail.clone(),
                }));
            }
            BrainEvent::ConfirmRequest(r) => {
                // A heard request always needs the person's own answer.
                let approved = r.wake != Some(true) && self.cfg.confirm == ConfirmPolicy::Approve && !self.stopped;
                // The id and size only: the summary can hold typed text (U3-15).
                self.note(format!(
                    "confirm {:?}: {} ({} characters)",
                    approved,
                    r.confirm_id,
                    r.summary.chars().count()
                ));
                if self.events.is_some() {
                    self.emit(SessionEvent::ConfirmDone {
                        confirm_id: r.confirm_id.clone(),
                        approved,
                    });
                }
                self.send(
                    ev::CONFIRM_REPLY,
                    &ConfirmReply {
                        confirm_id: r.confirm_id.clone(),
                        approved,
                    },
                )?;
            }
            BrainEvent::ConfirmDone(d) => {
                // B2: the brain answered its own question by voice. The local
                // click path sent confirm.reply already, so this one only
                // closes the ask (and lets a wake launch step follow it).
                let known = self.confirms.iter().any(|(id, _)| id == &d.confirm_id);
                self.confirms.retain(|(id, _)| id != &d.confirm_id);
                if self.launch_heard.as_ref().is_some_and(|(id, _, _)| id == &d.confirm_id) {
                    let (_, text, origin) = self.launch_heard.take().unwrap();
                    if d.approved {
                        // A spoken yes is the person's yes: grant the same
                        // one-use launch authority as a click.
                        self.launch_request = Some((text, origin, true));
                    }
                }
                if d.approved && self.stopped {
                    self.resume();
                }
                if known || self.events.is_some() {
                    self.emit(SessionEvent::ConfirmDone {
                        confirm_id: d.confirm_id.clone(),
                        approved: d.approved,
                    });
                }
            }
            BrainEvent::AxQuery(q) if q.at.is_some() => {
                // S12: the control under the point of a pixel click, for the
                // gate (never a value; only the target's when one is bound).
                let p = q.at.unwrap();
                let at = self
                    .mapping_for(Some(p.frame_seq))
                    .and_then(|m| Self::to_global(&m, p.x, p.y))
                    .and_then(|g| self.b.ax.at(g, self.binding()))
                    .filter(|f| !(f.role.is_empty() && f.title.is_empty()))
                    .map(|f| brain::AxFocus {
                        role: f.role,
                        title: f.title,
                        context: f.context.filter(|c| !c.is_empty()),
                        after_cmd: None,
                        program: f.program.filter(|p| !p.is_empty()),
                        page: None,
                        named_by: f.named_by.map(str::to_string),
                    });
                self.send(
                    ev::AX_RESULT,
                    &AxResult {
                        query_id: q.query_id.clone(),
                        app: None,
                        elements: Vec::new(),
                        frame: None,
                        at,
                    },
                )?;
            }
            BrainEvent::AxQuery(q) => {
                // Only the bound target's elements. Without one, the controls of the window
                // in front, whose picture the brain has already, and only in an acting mode.
                let (elements, frame) = match (self.binding(), self.frames.back().map(|(_, m)| *m)) {
                    (Some(target), Some(m)) => {
                        let tree = self.b.ax.tree(target, m.region, m.frame)?;
                        (privacy::query_elements(&tree, target, m.frame), Some(m.frame))
                    }
                    (None, Some(m)) if self.cfg.mode != Mode::DryRun => self
                        .b
                        .ax
                        .front_tree(m.region, m.frame)
                        .and_then(|(front, tree)| privacy::front_controls(&tree, front, m.frame))
                        .map_or((Vec::new(), None), |found| (found, Some(m.frame))),
                    _ => (Vec::new(), None),
                };
                let app = match &self.cfg.scope {
                    CaptureScope::Private { name, .. } => Some(name.clone()),
                    CaptureScope::FullScreen { .. } => None,
                };
                self.send(
                    ev::AX_RESULT,
                    &AxResult {
                        query_id: q.query_id.clone(),
                        app,
                        elements,
                        frame,
                        at: None,
                    },
                )?;
            }
            BrainEvent::TaskUpdated(t) => {
                let key = t.task_id.to_string();
                if matches!(t.state.as_str(), "active" | "queued") {
                    let new = self.tasks.insert(key.clone());
                    let own_command = match t.planned_by.as_deref() {
                        Some("builtin") => new && t.local.as_deref() == Some("command"),
                        // The decider named a command for the person's own
                        // words: the task began as one for the planner.
                        Some("words") => true,
                        _ => false,
                    };
                    if own_command
                        && t.state == "active"
                        && matches!(t.origin.as_deref(), Some("user" | "wake"))
                        && self.system_granted.insert(key.clone())
                    {
                        self.system_task = Some(key.clone());
                    }
                } else {
                    self.tasks.remove(&key);
                    self.system_granted.remove(&key);
                    if self.system_task.as_ref() == Some(&key) {
                        self.system_task = None;
                    }
                }
                // A finished task is safely retired: its ledger records are
                // never replayed again. The brain's ledger task id is the
                // session id and the task number (issue #11).
                if matches!(t.state.as_str(), "done" | "stopped")
                    && let Some(session) = self.session.as_deref()
                {
                    let num = match &t.task_id {
                        Value::Number(n) => Some(n.to_string()),
                        Value::String(s) => Some(s.clone()),
                        _ => None,
                    };
                    if let Some(num) = num {
                        self.ledger_retire(&format!("{session}:{num}"));
                    }
                }
                if t.state == "active" {
                    let builtin = t.planned_by.as_deref() == Some("builtin");
                    let direct = builtin
                        && self.launch_step()
                        && t.local.as_deref() == Some("command")
                        && self.voice_grant_current()
                        && self.launch_voice.is_some_and(|(origin, until, direct)| {
                            direct && t.origin.as_deref() == Some(origin) && Instant::now() < until
                        });
                    // B3: a heard task keeps the full wording in its title,
                    // wake name included; the confirmed request has the name
                    // stripped off.
                    let heard = without_wake_name(&t.title, self.wake_name.as_deref());
                    if direct && self.held_grant.is_some() {
                        // A hold authority is spent only by the open itself
                        // (`launch`) of a task the brain started from that
                        // very recording (`recording`), while it is held or
                        // just released: any other builtin of the person's
                        // can neither use nor spend it.
                        if t.recording.is_some() && t.recording == self.held_grant {
                            let origin = self.launch_voice.map_or("user", |(origin, _, _)| origin);
                            self.launch_task = Some((key.clone(), t.title.clone(), origin));
                            self.talk_launch = self.held_grant;
                        }
                    } else if direct {
                        let (origin, _, _) = self.launch_voice.take().unwrap();
                        self.launch_task = Some((key.clone(), t.title.clone(), origin));
                        self.talk_launch = None;
                    } else if let Some((request, origin, _)) = self.launch_request.take() {
                        let matches =
                            builtin && t.origin.as_deref() == Some(origin) && (t.title == request || heard == request);
                        self.launch_task = matches.then_some((key.clone(), t.title.clone(), origin));
                        // A matched local request or spoken/clicked approval authorizes its link.
                        self.launch_silent = matches;
                        self.talk_launch = None;
                    } else if !builtin
                        || self.launch_task.as_ref().is_some_and(|(id, title, origin)| {
                            id != &key || title != &t.title || t.origin.as_deref() != Some(*origin)
                        })
                    {
                        self.launch_task = None;
                    }
                } else if self.launch_task.as_ref().is_some_and(|(id, _, _)| id == &key) {
                    self.launch_task = None;
                }
                self.emit(SessionEvent::Task(t.clone()));
            }
            BrainEvent::SafetyStarted(s) => {
                let at = s.target.as_ref().and_then(|t| {
                    let m = self.mapping_for(s.frame_seq)?;
                    Self::to_global(&m, t.x, t.y)
                });
                self.emit(SessionEvent::SafetyStarted { event: s.clone(), at });
            }
            BrainEvent::SafetyFinished(s) => self.emit(SessionEvent::SafetyFinished(s.clone())),
            BrainEvent::Ink(i) => {
                let mapping = self.mapping_for(None);
                self.emit(SessionEvent::Ink {
                    ink: i.clone(),
                    mapping,
                });
            }
            BrainEvent::Clock(c) => self.emit(SessionEvent::Clock(c.clone())),
            BrainEvent::LiveState(l) => {
                self.live = l.on;
                self.live_asked = None;
                if l.on {
                    self.clear_launch();
                    self.talk_open = false;
                    self.talk_held = None;
                }
                self.emit(SessionEvent::LiveState(l.clone()));
            }
            BrainEvent::LiveTranscript(l) => self.emit(SessionEvent::LiveTranscript(l.clone())),
            BrainEvent::LiveActivity(l) => self.emit(SessionEvent::LiveActivity(l.clone())),
            BrainEvent::WakeState(w) => {
                if self.session.is_some() {
                    if !w.on || w.error.is_some() {
                        self.wake_listen = false;
                        self.talk_open = false;
                        self.wake_heard = false;
                        self.wake_request = false;
                    } else if let (Some(name), Some(word)) = (&self.wake_name, &w.word)
                        && *name == word.trim().to_lowercase()
                    {
                        self.wake_listen = true;
                    }
                    self.emit(SessionEvent::WakeState(w.clone()));
                }
            }
            BrainEvent::TalkState(t) => {
                if self.wake_listen && !self.live_on() {
                    self.talk_open = t.open;
                    self.emit(SessionEvent::TalkState(t.clone()));
                }
            }
            // S19: what the brain says it heard counts only while this client
            // listens for the name, after the proof, paired and rate limited.
            BrainEvent::WakeDetected(w) => {
                if self.take_wake_detected(&w.word, w.follow, Instant::now()) {
                    self.emit(SessionEvent::WakeDetected(w.clone()));
                } else {
                    self.note("wake: a detection this client did not listen for, dropped".into());
                }
            }
            BrainEvent::VoiceActNow(request) => {
                if self.voice_act_now()
                    && !self.stopped
                    && !self.live_on()
                    && self.confirms.is_empty()
                    && voice_act_phrase(&request.text)
                {
                    let current = self.voice_grant_current();
                    let direct = self.launch_voice.take().is_some_and(|(origin, until, direct)| {
                        current && direct && origin == request.origin && Instant::now() < until
                    });
                    let approved = self.launch_request.take().is_some_and(|(text, origin, approved)| {
                        approved && origin == request.origin && text == request.text
                    });
                    if direct || (approved && request.origin == "wake") {
                        self.emit(SessionEvent::VoiceActNow);
                    }
                }
            }
            BrainEvent::WakeEnded(w) => {
                if self.session.is_some() && self.wake_listen && std::mem::take(&mut self.wake_heard) {
                    self.wake_request = w.heard;
                    if w.heard {
                        self.wake_requests += 1;
                    }
                    self.emit(SessionEvent::WakeEnded(*w));
                } else {
                    self.note("wake: an end with no detection taken, dropped".into());
                }
            }
            // "Test the name" (wake.test.*): an answer counts only from a
            // proven brain, for the name this client asked it to test (S20).
            BrainEvent::WakeTestState(t) => {
                let asked = self.session.is_some()
                    && self.wake_test_name.as_ref().is_some_and(|name| {
                        !t.on || t.word.as_deref().is_some_and(|w| *name == w.trim().to_lowercase())
                    });
                if asked {
                    self.wake_test_on = t.on && t.error.is_none();
                    self.emit(SessionEvent::WakeTestState(t.clone()));
                } else {
                    self.note("wake test: a state for a test this client did not ask for, dropped".into());
                }
            }
            BrainEvent::WakeTestLevel(l) => {
                if self.session.is_some() && self.wake_test_on {
                    self.emit(SessionEvent::WakeTestLevel(*l));
                }
            }
            // A result follows the brain's on for this very ask: one still
            // on its way from an earlier test is dropped.
            BrainEvent::WakeTestResult(r) => {
                if self.session.is_some() && self.wake_test_on {
                    // The test is over on the brain's side: its audio stops here.
                    self.wake_test_on = false;
                    self.emit(SessionEvent::WakeTestResult(r.clone()));
                } else {
                    self.note("wake test: a result for a test this client did not ask for, dropped".into());
                }
            }
            BrainEvent::Other(kind) => {
                if self.events.is_some() {
                    self.note(format!("skipped a malformed {kind} from the brain"));
                }
            }
        }
        Ok(())
    }

    /// Run queued commands up to a `wait` that is not over, and send their
    /// results. It never sleeps: frames, queries and stop go on meanwhile.
    fn run_queue(&mut self) -> Result<(), String> {
        while let Some(c) = self.queue.front().cloned() {
            // The user moves first: a takeover or Esc twice since the last
            // command NACKs the rest, which then never run.
            if self.poll_user()? != Decision::Ignore {
                break;
            }
            let parsed = lines::parse(&c.line);
            if let Ok(Line::Wait { ms }) = parsed
                && !self.stopped
            {
                let now = Instant::now();
                if now < *self.wake.get_or_insert(now + Duration::from_millis(ms)) {
                    break;
                }
                self.wake = None;
            }
            if self.events.is_some() && self.system_pending.is_none() && self.opening.is_none() {
                let mapping = self.mapping_for(c.frame_seq.or(c.seq));
                let at = c
                    .target
                    .and_then(|t| mapping.as_ref().and_then(|m| Self::to_global(m, t.x, t.y)));
                self.emit(SessionEvent::Command {
                    cmd: c.clone(),
                    at,
                    mapping,
                });
            }
            let outcome = if let Some(opening) = &self.opening {
                let Some(answer) = opening.work.poll() else {
                    break;
                };
                self.opened(&c, answer)
            } else if let Ok(Line::System(action)) = parsed {
                let Some(outcome) = self.run_system(&c, action) else {
                    break;
                };
                outcome
            } else {
                // Every side effect records its ledger step right after it
                // runs (or answers before it runs); nothing is finalized
                // here for a step the ledger answered.
                let outcome = self.run(&c);
                if self.opening.is_some() {
                    continue; // on its way: its answer is asked for on every turn
                }
                outcome
            };
            let result = self.command_result(&c, outcome);
            self.emit(SessionEvent::CommandDone {
                cmd_id: result.cmd_id.clone(),
                ok: result.ok,
                error: result.error.clone(),
            });
            self.last_ran = Some((result.cmd_id.clone(), Instant::now()));
            self.finished.push(result);
            self.queue.pop_front();
        }
        self.send_results()
    }

    fn send_results(&mut self) -> Result<(), String> {
        if self.finished.is_empty() {
            return Ok(());
        }
        let results = std::mem::take(&mut self.finished);
        if self.events.is_none() {
            self.results.extend(results.iter().cloned());
        }
        self.send(ev::COMMAND_RESULTS, &CommandResults { results })
    }

    fn command_result(&self, c: &WireCommand, outcome: Result<Value, String>) -> CommandResult {
        let at = self.now();
        match outcome {
            Ok(observed) => CommandResult {
                cmd_id: c.cmd_id.clone(),
                ok: true,
                at,
                error: None,
                observed: Some(observed),
            },
            Err(error) => CommandResult {
                cmd_id: c.cmd_id.clone(),
                ok: false,
                at,
                error: Some(error),
                observed: None,
            },
        }
    }

    /// One `system` line. None while the OS is still at it: the line stays at
    /// the head of the queue and is asked again on the next turn.
    fn run_system(&mut self, c: &WireCommand, action: SystemAction) -> Option<Result<Value, String>> {
        if self.system_pending.is_none() {
            if !self.may_run_system(c) {
                return Some(Err("system_refused".into()));
            }
            self.system_task = None;
            match self.b.input.start_system(action) {
                Ok(work) => self.system_pending = Some(work),
                Err(error) => return Some(Err(error)),
            }
        }
        let result = self.system_pending.as_ref()?.poll()?;
        self.system_pending = None;
        Some(result.map(|()| json!({ "via": "system" })))
    }

    /// Only the one line of a task that the person asked for and Heffy planned
    /// itself, never a line from a model.
    fn may_run_system(&self, c: &WireCommand) -> bool {
        let acting = match self.cfg.mode {
            Mode::Guide => false,
            Mode::DryRun => self.launch_step(),
            _ => true,
        };
        acting
            && !self.stopped
            && self.session.is_some()
            && !self.live_on()
            && self.b.input.can_run_system()
            && c.mode == Some(self.cfg.mode)
            && c.task_id.is_some()
            && c.task_id == self.system_task
    }

    fn run(&mut self, c: &WireCommand) -> Result<Value, String> {
        if self.stopped {
            return Err("bad_command: stopped by the user".into());
        }
        // A `copy` line is the clipboard hook's side effect (core does not
        // parse it): run its authorization first, then the ledger check
        // immediately before the hook writes. Any other line the hook handles
        // (drawing) runs before parsing as before.
        let first = c
            .line
            .trim_start()
            .split(|ch: char| ch.is_whitespace() || ch == ',')
            .next()
            .unwrap_or("");
        let is_copy = first.eq_ignore_ascii_case("copy");
        let mut copy_ledgered = false;
        if is_copy && self.line_hook.is_some() {
            let bound = self.binding().is_some();
            safety::check_mode(self.cfg.mode, c.mode, self.cfg.drive_consent, bound)?;
            let acting = self.cfg.mode != Mode::DryRun && c.mode != Some(Mode::DryRun);
            if acting && let Some(step) = self.ledger_copy(c) {
                if let Some(r) = self.ledger_before(step) {
                    return r;
                }
                copy_ledgered = true;
            }
            let res = self.client_line(c);
            if copy_ledgered {
                let outcome = match &res {
                    Some(Ok(_)) => LedgerOutcome::Applied,
                    Some(Err(e)) if failure_is_no_effect(e) => LedgerOutcome::Failed,
                    Some(Err(_)) | None => LedgerOutcome::Uncertain,
                };
                // None means the hook did not handle it: nothing was written.
                self.ledger_after(c, if res.is_none() { LedgerOutcome::Failed } else { outcome });
            }
            if let Some(r) = res {
                return r;
            }
        } else if let Some(r) = self.client_line(c) {
            return r;
        }
        let line = lines::parse(&c.line).map_err(|e| format!("bad_command: {e}"))?;
        if !line.posts_input() {
            return Ok(json!({ "via": "noop" }));
        }
        if c.launch == Some(true)
            && let Line::Open { target } = &line
        {
            if c.mode != Some(self.cfg.mode) {
                return Err(open::LAUNCH_REFUSED.into());
            }
            return self.open_line(c, &line, target, true);
        }
        let target = self.binding();
        safety::check_mode(self.cfg.mode, c.mode, self.cfg.drive_consent, target.is_some())?;
        if line.is_element() {
            // The ledger check comes before resolving the element from the
            // table: an applied step whose table has since expired is still
            // answered from its original reservation, never looked up anew.
            if self.cfg.mode == Mode::DryRun {
                return self.run_element(c, &line);
            }
            let step = self.ledger_step(c, &line);
            let ledgered = step.is_some();
            if let Some(step) = step
                && let Some(r) = self.ledger_before(step)
            {
                return r;
            }
            let res = self.run_element(c, &line);
            if ledgered {
                self.ledger_after(c, ledger_outcome(&res));
            }
            return res;
        }
        if matches!(&line, Line::Release { key } if key == "all") {
            if self.cfg.mode == Mode::DryRun {
                return Ok(json!({ "via": "dry-run", "planned": ["release all"] }));
            }
            // The brain's own `release all` ends a drag where the pointer is.
            let released = self.release(false);
            return Ok(json!({ "via": "hid-events", "released": released }));
        }
        if let Line::Open { target } = &line {
            return self.open_line(c, &line, target, false);
        }
        let seq = c.frame_seq.or(c.seq).ok_or("no_frame_mapping")?;
        let mapping = self
            .frames
            .iter()
            .find(|(s, _)| *s == seq)
            .map(|(_, m)| *m)
            .ok_or("no_frame_mapping")?;
        let events = plan::plan(&line, &mapping)?;
        if self.cfg.mode == Mode::DryRun {
            let planned: Vec<String> = events.iter().map(ToString::to_string).collect();
            return Ok(json!({ "via": "dry-run", "planned": planned }));
        }
        let step = self.ledger_step(c, &line);
        let ledgered = step.is_some();
        if let Some(step) = step
            && let Some(r) = self.ledger_before(step)
        {
            return r;
        }
        let res = self.b.input.post(&events, self.cfg.mode, target);
        if ledgered {
            self.ledger_after(c, ledger_outcome(&res));
        }
        match res {
            Ok(via) => Ok(json!({ "via": via })),
            Err(e) => {
                // Part of the events may have gone out: let go of anything
                // the agent still holds before reporting the failure.
                let released = self.release_input();
                if !released.is_empty() {
                    self.note(format!("released after a failed post: {released:?}"));
                }
                if self.cfg.platform.as_deref() == Some("windows")
                    && self.cfg.mode == Mode::Background
                    && e == "off_target_window"
                    && let Some(hint) = refusal_hint(&events)
                {
                    self.refusals.push(InputRefusal {
                        cmd_id: c.cmd_id.clone(),
                        hint,
                    });
                }
                Err(e)
            }
        }
    }

    /// Let go of every key and button the agent holds (drive mode), as a stop
    /// does: a held mouse button goes back to where it went down first.
    /// Returns the names released; a failure is logged, never fatal.
    pub fn release_input(&mut self) -> Vec<String> {
        self.release(true)
    }

    fn release(&mut self, back: bool) -> Vec<String> {
        if self.cfg.mode.posts_nothing() {
            return Vec::new();
        }
        let res = if back {
            self.b.input.let_go()
        } else {
            self.b.input.release_all()
        };
        match res {
            Ok(names) => names,
            Err(e) => {
                self.note(format!("release failed: {e}"));
                Vec::new()
            }
        }
    }

    /// The OS user-input monitor, polled between brain messages and before
    /// every command.
    pub fn set_user_monitor(&mut self, monitor: UserMonitor) {
        self.monitor = Some(monitor);
    }

    /// Feed everything the user did since the last poll to the session.
    /// Returns the strongest decision (KillAll over Interrupt over Ignore).
    pub fn poll_user(&mut self) -> Result<Decision, String> {
        let events = match self.monitor.as_mut() {
            Some(m) => m(),
            None => return Ok(Decision::Ignore),
        };
        let mut strongest = Decision::Ignore;
        for e in events {
            match self.on_user_event(e)? {
                Decision::KillAll => strongest = Decision::KillAll,
                Decision::Interrupt if strongest == Decision::Ignore => strongest = Decision::Interrupt,
                _ => {}
            }
        }
        Ok(strongest)
    }

    /// `open "..."`: an app, a folder, a web link or a mail draft; no input
    /// events. Links are checked here (only http, https and mailto). A
    /// session with a target app opens only that app, or a web link in it
    /// when it is a browser: never a mail draft or a folder. The backend
    /// resolves the rest: dry-run only resolves, Background brings nothing
    /// forward, Drive brings what it opened forward and names it
    /// (`opened_app`, which the brain checks against the app in front).
    fn open_line(&mut self, c: &WireCommand, line: &Line, text: &str, launch: bool) -> Result<Value, String> {
        let text = text.trim();
        let link = open::link(text)?;
        let target: Option<(crate::privacy::TargetBinding, String)> = match &self.cfg.scope {
            CaptureScope::Private { binding, name, .. } => Some((*binding, name.clone())),
            CaptureScope::FullScreen { .. } => None,
        };
        if launch {
            return self.launch(c, line, text, link.as_ref());
        }
        if target.is_some() && link.as_ref().is_some_and(|l| l.mailto) {
            return Err(open::OFF_TARGET.into());
        }
        if !self.b.input.can_open() {
            // No launcher: only the target's own name may even be planned.
            let app = |s: &str| s.trim().to_lowercase().trim_end_matches(".exe").to_string();
            if let Some((_, t)) = &target
                && (link.is_some() || app(text) != app(t))
            {
                return Err(open::OFF_TARGET.into());
            }
            if self.cfg.mode == Mode::DryRun {
                return Ok(json!({ "via": "dry-run", "planned": ["open"] }));
            }
            return Err(open::UNSUPPORTED.into());
        }
        let step = self.ledger_step(c, line);
        let ledgered = step.is_some();
        if let Some(step) = step
            && let Some(r) = self.ledger_before(step)
        {
            return r;
        }
        let work = self.b.input.start_open(&open::OpenRequest {
            text,
            link: link.as_ref(),
            mode: self.cfg.mode,
            target: target.as_ref().map(|(b, n)| (*b, n.as_str())),
            launch: false,
        });
        self.opening = Some(Opening {
            work,
            ledgered,
            launch: None,
        });
        Ok(Value::Null)
    }

    /// What the OS answered to the `open` at the head of the queue.
    fn opened(&mut self, c: &WireCommand, answer: Result<open::OpenOutcome, String>) -> Result<Value, String> {
        let Some(Opening { ledgered, launch, .. }) = self.opening.take() else {
            return Err("bad_command: nothing is being opened".into());
        };
        if ledgered {
            self.ledger_after(c, ledger_outcome(&answer));
        }
        let out = answer?;
        // Only an app is waited for: a page or a folder shows its window later.
        if out.via != "dry-run" && out.kind == open::OpenKind::App {
            self.last_opened = Some(Instant::now());
        }
        let Some(asked) = launch else {
            let mut observed = json!({ "via": out.via, "open": out.kind.as_str() });
            if self.cfg.mode == Mode::Drive
                && let Some(app) = out.opened_app
            {
                observed["opened_app"] = json!(app);
            }
            return Ok(observed);
        };
        let launched = out.via != "dry-run";
        if launched {
            let name = out.opened_app.clone().unwrap_or(asked);
            // The kind only: a spoken link or name (a query, a file name)
            // never reaches the app's log.
            self.note(format!("launch step: opened {}", out.kind.as_str()));
            self.emit(SessionEvent::Opened {
                kind: out.kind,
                name,
                exe: out.exe.clone(),
            });
        }
        Ok(json!({ "via": out.via, "open": out.kind.as_str(), "launched": launched }))
    }

    /// This session is the launch step: offered `open.launch`, may launch.
    fn launch_step(&self) -> bool {
        self.cfg.open_launch && self.cfg.owner.is_some() && self.b.input.can_open()
    }

    fn voice_act_now(&self) -> bool {
        self.cfg.owner.is_some() && self.cfg.extra_capabilities.iter().any(|cap| cap == ev::VOICE_ACT_NOW)
    }

    fn clear_launch(&mut self) {
        self.launch_request = None;
        self.launch_task = None;
        self.launch_voice = None;
        self.launch_silent = false;
        self.launch_heard = None;
        self.held_grant = None;
        self.talk_launch = None;
        self.held_task_until = None;
    }

    /// A real open with one-use authority tied to the person's own request.
    /// Only an installed app by name, a home folder or an HTTP(S) link can
    /// reach the launcher. Other commands still use the usual mode and scope.
    fn launch(&mut self, c: &WireCommand, line: &Line, text: &str, link: Option<&open::Link>) -> Result<Value, String> {
        let wake = self.wake_name.as_deref();
        let allowed = self
            .launch_task
            .as_ref()
            .is_some_and(|(_, request, _)| open::launch_matches(without_wake_name(request, wake), text));
        // An open the hold authority matched: while its own recording is
        // still held and the authority unspent, or inside the window after
        // its release.
        let now = Instant::now();
        // The open line itself must carry that recording.
        let held_ok = match (self.talk_launch, self.held_task_until) {
            (Some(id), _) => {
                c.recording == Some(id)
                    && self.talk_held == Some(id)
                    && self.held_grant == Some(id)
                    && self.launch_voice.is_some_and(|(_, until, _)| now < until)
            }
            (None, Some((id, until))) => c.recording == Some(id) && now < until,
            (None, None) => true,
        };
        if !self.launch_step() || self.live_on() || !allowed || !held_ok {
            return Err(open::LAUNCH_REFUSED.into());
        }
        let ok = match link {
            Some(l) => {
                !l.mailto
                    && (self.launch_silent
                        || open::known_site(&l.url)
                        || self
                            .launch_task
                            .as_ref()
                            .is_some_and(|(_, _, origin)| *origin != "wake"))
            }
            None => open::launch_name(text),
        };
        if !ok {
            return Err(open::LAUNCH_REFUSED.into());
        }
        // The ledger check sits after the one-use authority was checked and
        // immediately before the real launch: a repeated step never opens
        // twice.
        let step = self.ledger_step(c, line);
        let ledgered = step.is_some();
        if let Some(step) = step
            && let Some(r) = self.ledger_before(step)
        {
            return r;
        }
        self.launch_task = None;
        self.held_task_until = None;
        if self.talk_launch.take().is_some() {
            // One open per hold authority.
            self.launch_voice = None;
            self.held_grant = None;
        }
        let work = self.b.input.start_open(&open::OpenRequest {
            text,
            link,
            mode: Mode::DryRun,
            target: None,
            launch: true,
        });
        self.opening = Some(Opening {
            work,
            ledgered,
            launch: Some(text.to_string()),
        });
        Ok(Value::Null)
    }

    fn run_element(&mut self, c: &WireCommand, line: &Line) -> Result<Value, String> {
        let target = self.binding().ok_or("no_target_app")?;
        let r = c.element.as_ref().ok_or("bad_command: element line without a table")?;
        let n = match line {
            Line::PressElement { n } | Line::TypeElement { n, .. } | Line::FocusElement { n } => *n,
            _ => unreachable!(),
        };
        if n != r.n {
            return Err("bad_command: element id differs from the table reference".into());
        }
        let (_, table) = self.tables.iter().find(|(t, _)| *t == r.table).ok_or("stale_target")?;
        let el = table.iter().find(|e| e.n == Some(n)).cloned().ok_or("stale_target")?;
        // Re-read: the element must still be there with the same role, name and frame.
        let m = self.frames.back().map(|(_, m)| *m).ok_or("no_frame_mapping")?;
        let tree = self.b.ax.tree(target, m.region, m.frame)?;
        let (now, _) = privacy::element_table(&tree, target, m.frame);
        let same = |e: &AxElement| {
            e.role == el.role
                && (
                    e.title.as_ref(),
                    e.label.as_ref(),
                    e.placeholder.as_ref(),
                    e.id.as_ref(),
                ) == (
                    el.title.as_ref(),
                    el.label.as_ref(),
                    el.placeholder.as_ref(),
                    el.id.as_ref(),
                )
                && (e.x - el.x).abs() <= 1
                && (e.y - el.y).abs() <= 1
                && (e.w - el.w).abs() <= 1
                && (e.h - el.h).abs() <= 1
        };
        let current = now.into_iter().find(same).ok_or("stale_target")?;
        let action = match line {
            Line::PressElement { .. } => AxAction::Press,
            Line::FocusElement { .. } => AxAction::Focus,
            Line::TypeElement { text, .. } => AxAction::Insert(text.clone()),
            _ => unreachable!(),
        };
        if current.enabled == Some(false) && action != AxAction::Focus {
            return Err("element_disabled".into());
        }
        // Background mode must not steal foreground focus (#747): a Focus
        // action (or Press on a text field, which focuses) is refused
        // recoverably so the planner can use coordinates or ask for Drive.
        // Dry-run above already planned it without posting anything.
        if self.cfg.mode == Mode::Background
            && (matches!(action, AxAction::Focus)
                || (matches!(action, AxAction::Press)
                    && matches!(current.role.as_str(), "field" | "combobox" | "document")))
        {
            return Err(
                "background_focus: focusing would steal the foreground in Background mode; use coordinates or Drive mode"
                    .into(),
            );
        }
        let read_back = json!({ "role": current.role, "title": current.title, "label": current.label });
        if self.cfg.mode == Mode::DryRun {
            let verb = match action {
                AxAction::Press => "press",
                AxAction::Focus => "focus",
                AxAction::Insert(_) => "insert",
            };
            return Ok(json!({ "via": "dry-run", "planned": [format!("ax {verb} #{n}")], "element": read_back }));
        }
        let via = self.b.ax.act(target, &current, &action)?;
        Ok(json!({ "via": via, "element": read_back }))
    }

    /// Feed one user input event from the OS monitor. Esc twice stops the
    /// session for good; other user input NACKs what is in flight.
    ///
    /// Takeover follows the macOS client: it applies while commands are in
    /// flight or the agent holds a key or button, and not in background or
    /// guide mode (the user keeps working elsewhere there). Esc twice applies
    /// in every mode. Both let go of whatever the agent holds.
    pub fn on_user_event(&mut self, e: UserEvent) -> Result<Decision, String> {
        let interrupts = !matches!(self.cfg.mode, Mode::Background | Mode::Guide);
        // While a program starts, Heffy does nothing the person could be in the way of.
        let waits = self.opening.is_some() && self.queue.len() == 1;
        let busy = interrupts && (!self.queue.is_empty() && !waits || !self.b.input.held().is_empty());
        let d = self.arbiter.observe(e, busy);
        match d {
            Decision::Ignore => {}
            Decision::Interrupt => self.halt(NackScope::UserInput)?,
            Decision::KillAll => self.stop_all()?,
        }
        Ok(d)
    }

    /// Withdraw what is queued, let go of held input, and tell the brain.
    fn halt(&mut self, scope: NackScope) -> Result<(), String> {
        self.clear_launch();
        self.system_pending = None;
        self.opening = None;
        self.system_task = None;
        let released = self.release_input();
        self.wake = None;
        let cmd_ids: Vec<String> = self.queue.drain(..).map(|c| c.cmd_id).collect();
        let at = self.now();
        self.finished.extend(cmd_ids.iter().map(|id| CommandResult {
            cmd_id: id.clone(),
            ok: false,
            at,
            error: Some("bad_command: interrupted by the user".into()),
            observed: None,
        }));
        self.emit(SessionEvent::Nack {
            scope,
            cmd_ids: cmd_ids.clone(),
            released: released.clone(),
        });
        let nack = InputNack {
            scope,
            cmd_ids,
            released,
        };
        self.send(ev::INPUT_NACK, &nack)?;
        self.send_results()
    }

    /// `client.state` with the pointer and held keys. `frontmost` is the
    /// frontmost app instance; only the target's name is ever sent.
    pub fn send_state(
        &mut self,
        held: Vec<String>,
        pointer: Point,
        frontmost: Option<TargetBinding>,
    ) -> Result<(), String> {
        let state = self.state(held, pointer, frontmost);
        self.send(ev::CLIENT_STATE, &state)
    }

    /// `client.state` now: held keys, the pointer, the target's name when it
    /// is in front, and the focused element (`ax_focus`) of the target, or
    /// of the app in front without one, with the last command that had run
    /// when it was read.
    fn state(&mut self, held: Vec<String>, pointer: Point, frontmost: Option<TargetBinding>) -> ClientState {
        let after_cmd = self.last_ran.as_ref().map(|(id, _)| id.clone());
        let ax_focus = self.b.ax.focused(self.binding()).map(|f| brain::AxFocus {
            role: f.role,
            title: f.title,
            context: f.context.filter(|c| !c.is_empty()),
            after_cmd,
            program: f.program.filter(|p| !p.is_empty()),
            page: f.page.map(str::to_string),
            named_by: None,
        });
        ClientState {
            held,
            frontmost_app: privacy::frontmost_for_wire(frontmost, &self.cfg.scope),
            pointer,
            drive_consent: (self.cfg.mode == Mode::Drive).then_some(self.cfg.drive_consent),
            ax_focus,
            frames_held: self.frames_held.as_ref().map(|(why, _)| why.clone()),
            frames_held_since: self.frames_held.as_ref().map(|(_, t)| *t),
            // The brain starts an early open only for the recording held now
            // and puts this number on it (capability `open.launch.early`).
            talk_recording: self.talk_held.filter(|_| self.launch_step()),
        }
    }

    /// Send `client.state` when it changed, as on macOS: the pointer only
    /// coarsely. `ui` is the pointer and front app instance a UI reports;
    /// None reads them from the capture backend (no state when it cannot
    /// tell where the pointer is). Nothing while commands are queued. Also
    /// once after an app opened, and once more [`FOCUS_SETTLE`] after a
    /// command ran, so the brain gets a focus report it trusts. Returns
    /// whether one went out.
    pub fn report_state(&mut self, ui: Option<(Point, Option<TargetBinding>)>) -> Result<bool, String> {
        if self.busy() {
            return Ok(false);
        }
        let (pointer, frontmost) = match ui {
            Some(v) => v,
            None => match self.b.capture.pointer() {
                Some([x, y]) => (Point { x, y }, self.b.capture.frontmost()),
                None => return Ok(false),
            },
        };
        let pointer = Point {
            x: pointer.x.round(),
            y: pointer.y.round(),
        };
        let held = self.held();
        let state = self.state(held, pointer, frontmost);
        let key = StateKey::of(&state);
        let now = Instant::now();
        let sent_at = self.state_sent.as_ref().map(|(_, t)| *t);
        let changed = self.state_sent.as_ref().is_none_or(|(k, _)| *k != key);
        let settle = self.last_ran.as_ref().is_some_and(|(_, ran)| {
            let due = *ran + FOCUS_SETTLE;
            now >= due && sent_at.is_none_or(|t| t < due)
        });
        let opened = self.last_opened.is_some_and(|at| sent_at.is_none_or(|t| t < at));
        if !changed && !settle && !opened {
            return Ok(false);
        }
        self.send(ev::CLIENT_STATE, &state)?;
        self.state_sent = Some((key, now));
        Ok(true)
    }

    /// The CLI prints these once at exit, after releasing input.
    pub fn refusal_hints(&self) -> impl Iterator<Item = String> + '_ {
        self.refusals.iter().map(|r| format!("{}: {}", r.cmd_id, r.hint))
    }
}

/// Unicode format characters (Cf) the brain strips from an inserted answer:
/// bidi controls, zero-width marks, the BOM, invisible operators.
pub fn is_format_char(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{0600}'..='\u{0605}' | '\u{061C}' | '\u{06DD}' | '\u{070F}' | '\u{180E}'
        | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}')
}

/// Sending after the link was lost.
pub const NOT_CONNECTED: &str = "not connected to the brain";

/// What the app shows when another program answers on the brain's port.
pub const UNVERIFIED_BRAIN: &str = "Another program is answering on the brain's port and could not prove it is the brain this app started. Nothing was sent to it.";

/// Exit, an error or a panic: never leave a key or button down.
impl<T: Transport> Drop for Client<T> {
    fn drop(&mut self) {
        let _ = self.release_input();
    }
}

/// Strip the configured wake name and punctuation said with it from the
/// title of a heard task, leaving the request as the person said it.
fn without_wake_name<'a>(title: &'a str, name: Option<&str>) -> &'a str {
    let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else {
        return title.trim();
    };
    let head = title.trim_start();
    let count = name.chars().count();
    let prefix: String = head.chars().take(count).collect();
    if prefix.to_lowercase() != name.to_lowercase() {
        return head;
    }
    let rest = head.char_indices().nth(count).map_or("", |(i, _)| &head[i..]);
    rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-' | '\u{2014}' | '.' | '!'))
        .trim()
}

/// A new spoken request can authorize only the immediate transcription.
const VOICE_REQUEST_WINDOW: Duration = Duration::from_secs(30);
/// How long a `live.start` with no `live.state` yet keeps audio from
/// granting a launch authority (a brain that never answers does not turn
/// voice launches off for good).
const LIVE_ASKED_WINDOW: Duration = Duration::from_secs(15);

/// The words "Heffy, do it right away", with or without the name.
fn voice_act_phrase(text: &str) -> bool {
    let mut phrase = text.trim().trim_end_matches(['.', '!', '?', '…']).trim().to_lowercase();
    let prefixes = [
        "hey heffy,",
        "hey heffy ",
        "heffy,",
        "heffy ",
        "хэй хеффи,",
        "хэй хеффи ",
        "хэй хэффи,",
        "хэй хэффи ",
        "хеффи,",
        "хеффи ",
        "хэффи,",
        "хэффи ",
    ];
    if let Some(prefix) = prefixes.iter().find(|p| phrase.starts_with(**p)) {
        phrase = phrase[prefix.len()..].trim().to_string();
    }
    matches!(phrase.as_str(), "делай сразу" | "do it right away")
}

/// Detections closer than this are not taken (S19).
const WAKE_MIN_GAP: Duration = Duration::from_secs(1);
/// At most this many detections a minute are taken (S19).
const WAKE_MAX_PER_MINUTE: usize = 10;

/// Takes a detection at `now` when it keeps to the rate, and records it.
fn wake_rate_ok(hits: &mut VecDeque<Instant>, now: Instant) -> bool {
    detection_rate_ok(hits, now, WAKE_MAX_PER_MINUTE, WAKE_MIN_GAP)
}

fn detection_rate_ok(hits: &mut VecDeque<Instant>, now: Instant, max: usize, min_gap: Duration) -> bool {
    while hits
        .front()
        .is_some_and(|t| now.saturating_duration_since(*t) >= Duration::from_secs(60))
    {
        hits.pop_front();
    }
    if hits.len() >= max || hits.back().is_some_and(|t| now.saturating_duration_since(*t) < min_gap) {
        return false;
    }
    hits.push_back(now);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partially_applied_typed_text_is_never_a_retryable_failure() {
        // The Windows typing watch stops on a held modifier between typed
        // characters: a prefix is already on screen, so the result is a
        // partial application (Uncertain), never a no-effect failure a
        // retry could repeat.
        let err = "partially_applied: typing stopped after a prefix was posted: bad_command: release Shift";
        assert!(!failure_is_no_effect(err));
        assert_eq!(ledger_outcome::<()>(&Err(err.into())), LedgerOutcome::Uncertain);
        assert_eq!(
            ledger_outcome::<()>(&Err("bad_command: release Shift".into())),
            LedgerOutcome::Failed
        );
    }

    #[test]
    fn wake_detections_keep_to_the_rate() {
        let mut hits = VecDeque::new();
        let t0 = Instant::now();
        let at = |s: f64| t0 + Duration::from_secs_f64(s);
        assert!(wake_rate_ok(&mut hits, at(0.0)));
        assert!(!wake_rate_ok(&mut hits, at(0.5)), "closer than a second");
        for i in 1..10 {
            assert!(wake_rate_ok(&mut hits, at(i as f64 * 1.5)), "{i}");
        }
        assert!(!wake_rate_ok(&mut hits, at(20.0)), "ten a minute");
        assert!(wake_rate_ok(&mut hits, at(60.5)), "the first one aged out");
    }

    #[test]
    fn follow_detections_allow_sixty_per_minute_without_a_gap() {
        let mut hits = VecDeque::new();
        let now = Instant::now();
        for _ in 0..60 {
            assert!(detection_rate_ok(&mut hits, now, 60, Duration::ZERO));
        }
        assert!(!detection_rate_ok(&mut hits, now, 60, Duration::ZERO));
        assert!(detection_rate_ok(
            &mut hits,
            now + Duration::from_secs(60),
            60,
            Duration::ZERO
        ));
    }

    #[test]
    fn a_refusal_hint_needs_one_unambiguous_input_family() {
        use crate::lines::parse;
        use crate::plan::plan;
        let m = Mapping {
            region: [0.0, 0.0, 10.0, 10.0],
            frame: [10, 10],
        };
        let planned = |l: &str| plan(&parse(l).unwrap(), &m).unwrap();
        assert_eq!(refusal_hint(&planned("click 1 1")), Some(POINTER_REFUSAL_HINT));
        assert_eq!(refusal_hint(&planned(r#"type "x""#)), Some(KEYBOARD_REFUSAL_HINT));
        assert_eq!(refusal_hint(&planned("press a")), Some(KEYBOARD_REFUSAL_HINT));
        assert_eq!(refusal_hint(&planned("wait 10")), None, "sleeps only");
        assert_eq!(refusal_hint(&[]), None, "nothing to post");
        let mixed = [planned("click 1 1"), planned("press a")].concat();
        assert_eq!(refusal_hint(&mixed), None, "both families: no guess");
    }
}
