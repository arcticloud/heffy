//! Client <-> brain wire contract, v1, shared by the Rust clients and the
//! Rust brain. The source of truth is `protocol/heffy-protocol.v1.json`;
//! `clients/core/tests/spec.rs` checks the client side of this file against
//! it and `clients/protocol/tests/spec.rs` the brain side ([`brain`]).
//!
//! The client payload types below are what the Windows and Linux clients
//! send (a subset of each schema). [`brain`] holds what the brain receives:
//! every field of every client-to-brain payload.

pub mod brain;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SESSION_PATH: &str = "/v1/session";
pub const DEFAULT_BRAIN_URL: &str = "ws://127.0.0.1:8765/v1/session";

pub mod ev {
    // client -> brain
    pub const SESSION_CREATE: &str = "session.create";
    pub const INPUT_TEXT_APPEND: &str = "input.text.append";
    pub const INPUT_AUDIO_END: &str = "input.audio.end";
    /// Follow-up answer recording after a question back (origin follow_up).
    pub const INPUT_FOLLOWUP_START: &str = "input.followup.start";
    pub const INPUT_FOLLOWUP_END: &str = "input.followup.end";
    pub const INPUT_FOLLOWUP_CANCEL: &str = "input.followup.cancel";
    pub const COMMAND_RESULTS: &str = "computer.command.results";
    pub const INPUT_NACK: &str = "computer.input.nack";
    pub const TASK_ACTIVATE: &str = "task.activate";
    pub const TASK_DISMISS: &str = "task.dismiss";
    pub const TASK_FINISH: &str = "task.finish";
    pub const CONFIRM_REPLY: &str = "confirm.reply";
    /// Spoken yes/no readiness and real output level for an open confirmation.
    pub const CONFIRM_VOICE: &str = "confirm.voice";
    pub const CLIENT_STATE: &str = "client.state";
    pub const FRAME_META: &str = "media.frame.meta";
    pub const LIVE_START: &str = "live.start";
    pub const LIVE_STOP: &str = "live.stop";
    pub const AX_RESULT: &str = "ax.result";
    pub const AX_ELEMENTS: &str = "ax.elements";
    /// macOS app companion events; this skeleton does not send them yet.
    pub const MEMORY_SET: &str = "memory.set";
    pub const ROUTINES_SET: &str = "routines.set";
    /// The routines of instant commands the app saved (sent only to a brain
    /// whose session.created says `local_routines`).
    pub const LOCAL_ROUTINES_SET: &str = "local_routines.set";
    pub const ANSWER_INSERT: &str = "answer.insert";
    /// TODO(draw): drawing feedback (docs/draw.md); sent only by clients with
    /// the `draw` capability, which this client does not have yet.
    pub const DRAW_EVENT: &str = "draw.event";
    // brain -> client
    pub const SESSION_CREATED: &str = "session.created";
    pub const LABEL_UPDATED: &str = "computer.label.updated";
    pub const COMMANDS: &str = "computer.commands";
    pub const SAFETY_STARTED: &str = "computer.safety.started";
    pub const SAFETY_FINISHED: &str = "computer.safety.finished";
    pub const CONFIRM_REQUEST: &str = "confirm.request";
    /// The brain resolved a confirmation by voice: close it, do not reply.
    pub const CONFIRM_DONE: &str = "confirm.done";
    pub const INK_DRAW: &str = "ink.draw";
    pub const SAY: &str = "say";
    pub const TASK_UPDATED: &str = "task.updated";
    pub const CLOCK_REPORT: &str = "clock.report";
    pub const ERROR: &str = "error";
    pub const LIVE_STATE: &str = "live.state";
    pub const LIVE_TRANSCRIPT: &str = "live.transcript";
    pub const LIVE_ACTIVITY: &str = "live.activity";
    pub const AX_QUERY: &str = "ax.query";
    /// Listen for the assistant's name (capability `wake`), and stop.
    pub const WAKE_START: &str = "wake.start";
    pub const WAKE_STOP: &str = "wake.stop";
    /// After `wake.ended {heard: true}`: was this computer playing sound (S17).
    pub const WAKE_SOUND: &str = "wake.sound";
    pub const WAKE_STATE: &str = "wake.state";
    pub const WAKE_DETECTED: &str = "wake.detected";
    pub const VOICE_ACT_NOW: &str = "voice.mode";
    pub const WAKE_ENDED: &str = "wake.ended";
    pub const TALK_STATE: &str = "talk.state";
    /// Test the name for 10 s (Settings > Voice); the brain says `wake_test`.
    pub const WAKE_TEST_START: &str = "wake.test.start";
    pub const WAKE_TEST_STOP: &str = "wake.test.stop";
    pub const WAKE_TEST_STATE: &str = "wake.test.state";
    pub const WAKE_TEST_LEVEL: &str = "wake.test.level";
    pub const WAKE_TEST_RESULT: &str = "wake.test.result";
}

pub const CLIENT_TO_BRAIN: [&str; 29] = [
    ev::SESSION_CREATE,
    ev::INPUT_TEXT_APPEND,
    ev::INPUT_AUDIO_END,
    ev::INPUT_FOLLOWUP_START,
    ev::INPUT_FOLLOWUP_END,
    ev::INPUT_FOLLOWUP_CANCEL,
    ev::COMMAND_RESULTS,
    ev::INPUT_NACK,
    ev::TASK_ACTIVATE,
    ev::TASK_DISMISS,
    ev::TASK_FINISH,
    ev::CONFIRM_REPLY,
    ev::CONFIRM_VOICE,
    ev::CLIENT_STATE,
    ev::FRAME_META,
    ev::LIVE_START,
    ev::LIVE_STOP,
    ev::AX_RESULT,
    ev::AX_ELEMENTS,
    ev::MEMORY_SET,
    ev::ROUTINES_SET,
    ev::LOCAL_ROUTINES_SET,
    ev::ANSWER_INSERT,
    ev::DRAW_EVENT,
    ev::WAKE_START,
    ev::WAKE_STOP,
    ev::WAKE_SOUND,
    ev::WAKE_TEST_START,
    ev::WAKE_TEST_STOP,
];
pub const BRAIN_TO_CLIENT: [&str; 24] = [
    ev::SESSION_CREATED,
    ev::LABEL_UPDATED,
    ev::COMMANDS,
    ev::SAFETY_STARTED,
    ev::SAFETY_FINISHED,
    ev::CONFIRM_REQUEST,
    ev::CONFIRM_DONE,
    ev::INK_DRAW,
    ev::SAY,
    ev::TASK_UPDATED,
    ev::CLOCK_REPORT,
    ev::ERROR,
    ev::LIVE_STATE,
    ev::LIVE_TRANSCRIPT,
    ev::LIVE_ACTIVITY,
    ev::AX_QUERY,
    ev::WAKE_STATE,
    ev::WAKE_DETECTED,
    ev::WAKE_ENDED,
    ev::TALK_STATE,
    ev::VOICE_ACT_NOW,
    ev::WAKE_TEST_STATE,
    ev::WAKE_TEST_LEVEL,
    ev::WAKE_TEST_RESULT,
];

/// Capabilities every Rust client implements. The CLI sends these only; the
/// desktop app adds [`CAP_LIVE`] and [`CAP_VOICE_OUT`] through
/// `ClientConfig::extra_capabilities`, because only it has a microphone and
/// a speaker.
pub const CAPABILITIES: [&str; 2] = ["ax.query", "ax.elements"];
/// `open "..."` (apps, folders, web links, mail drafts): sent by a client
/// whose input backend can open (`Input::can_open`). The brain plans open
/// lines only for clients that send it (macOS clients always can).
pub const CAP_OPEN: &str = "open";
/// The launch step of "Do it for me": the person picked Background but no
/// app yet, so the session runs in dry-run, and the person's own `open`
/// (`WireCommand::launch`) opens for real. Sent only with [`CAP_OPEN`] and
/// only when `ClientConfig::open_launch` is set.
pub const CAP_OPEN_LAUNCH: &str = "open.launch";
/// The direct-launch contract, sent with [`CAP_OPEN_LAUNCH`]. The brain
/// may start a paired wake open or a talk-key open without a question,
/// and a wake task title may keep the spoken name. A client that offers only
/// `open.launch` keeps the older contract: a confirmed transcript before a
/// spoken launch and the stripped request as the exact task title.
pub const CAP_OPEN_LAUNCH_DIRECT: &str = "open.launch.direct";
/// Sent with [`CAP_OPEN_LAUNCH_DIRECT`]: the client holds the talk-key launch
/// authority while the keys are held, not only after the release, so the
/// brain may start a talk-key open from a stable partial transcript while the
/// person is still speaking. Without it the brain waits for the release.
pub const CAP_OPEN_LAUNCH_EARLY: &str = "open.launch.early";
/// The client runs `system` lines: it can lock the computer and change the
/// brightness of the screen.
pub const CAP_SYSTEM_BASIC: &str = "system.basic";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemAction {
    Lock,
    Brightness(Brightness),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brightness {
    Absolute(u8),
    Relative(i8),
}
/// Live mode (`live.start`, continuous audio and frames).
pub const CAP_LIVE: &str = "live";
/// The brain may send the Live model's voice (media kind 3).
pub const CAP_VOICE_OUT: &str = "voice.out";
/// Wake word listening (`wake.start`): the desktop app streams the microphone
/// and the brain's local detector listens for the assistant's name.
pub const CAP_WAKE: &str = "wake";
/// Continuous conversation after the name (`talk.state`).
pub const CAP_WAKE_TALK: &str = "wake.talk";
/// Sent with [`CAP_WAKE_TALK`]: `client.state` follows the app in front while
/// the person speaks and while the conversation is open, and a request's frame
/// goes out only when no command of it ran at once. So the brain runs a
/// shortcut without waiting for a picture of the screen.
pub const CAP_WAKE_TALK_STATE: &str = "wake.talk.state";
/// `ax.query` with `at`: the client names the control under a point before
/// a pixel click (S12). Sent by a client whose accessibility backend can
/// (`Accessibility::names_points`).
pub const CAP_AX_AT: &str = "ax.at";

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Plan every event, post nothing. The default.
    #[default]
    DryRun,
    /// Act on the bound target app only, without the user's pointer.
    Background,
    /// Post real input; needs explicit drive consent.
    Drive,
    /// Explain, point and draw; never act. The client refuses every
    /// input-posting command itself, whatever the brain sends.
    Guide,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::DryRun => "dry-run",
            Mode::Background => "background",
            Mode::Drive => "drive",
            Mode::Guide => "guide",
        }
    }
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "dry-run" => Some(Mode::DryRun),
            "background" => Some(Mode::Background),
            "drive" => Some(Mode::Drive),
            "guide" => Some(Mode::Guide),
            _ => None,
        }
    }
    /// Modes where nothing is ever posted to an app.
    pub fn posts_nothing(self) -> bool {
        matches!(self, Mode::DryRun | Mode::Guide)
    }
}

/// `platform` in session.create: which keyboard the planner writes for
/// (ctrl shortcuts on Windows and Linux, cmd on macOS).
pub const PLATFORMS: [&str; 3] = ["macos", "windows", "linux"];

/// The platform a client binary declares, from its name: "heffy-windows/…"
/// is windows, "heffy-linux/…" linux. Other names (tests) declare none and
/// the brain assumes macOS.
pub fn platform_of(client_name: &str) -> Option<&'static str> {
    let base = client_name.split('/').next().unwrap_or_default();
    match base {
        "heffy-windows" => Some("windows"),
        "heffy-linux" => Some("linux"),
        _ => None,
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Envelope {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default)]
    pub ts: f64,
    pub data: Value,
}

// ------------------------------------------------------------------ client -> brain

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    pub id: u32,
    pub width_pt: f64,
    pub height_pt: f64,
    pub scale: f64,
    pub origin: [f64; 2],
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SessionCreate {
    pub client: String,
    pub displays: Vec<DisplayInfo>,
    pub modes: Vec<Mode>,
    pub mode: Mode,
    pub input_backend: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_app: Option<String>,
    pub capabilities: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drive_consent: Option<bool>,
    /// macos, windows or linux; absent: the brain assumes its own OS.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    /// `screen` or `app` (Private mode). Absent: the brain infers it from
    /// `target_app`, as for older clients; the CLI leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<String>,
    /// false: the brain never asks (only honoured for the owner app).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmations: Option<bool>,
    /// false: the user's per-app notes stay out of the prompt this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_notes: Option<bool>,
    /// Fresh per session, from the app that started the brain only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_nonce: Option<String>,
    /// hex HMAC-SHA256(owner token, "heffy owner app\n" + nonce); the
    /// token itself never crosses the socket.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_proof: Option<String>,
}

/// `input.audio.end`: push to talk released. `pointer` (global points) is
/// where a spoken "click" lands; the brain reads it, Swift sends it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct InputAudioEnd {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<Point>,
}

/// `input.followup.start`: the answer recording to the one open question
/// `question_id` of task `task_id`, always origin `follow_up`. The audio
/// that follows is media kind 4 (`followup_audio`), never push to talk.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InputFollowUpStart {
    pub origin: String,
    pub task_id: i64,
    pub question_id: String,
    pub recording_id: String,
}

/// `input.followup.end`: the answer recording ended on silence.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InputFollowUpEnd {
    pub origin: String,
    pub task_id: i64,
    pub question_id: String,
    pub recording_id: String,
}

/// `input.followup.cancel`: discard the answer recording and close the
/// question without submitting anything (Stop, timeout, lock, no answer).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InputFollowUpCancel {
    pub origin: String,
    pub task_id: i64,
    pub question_id: String,
    pub recording_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FrameMeta {
    pub seq: u32,
    pub width: u32,
    pub height: u32,
    pub display: u32,
    pub scale: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_rect: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<[f64; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows: Option<u32>,
    /// When the pixels were captured (session clock, never after the frame's
    /// ts). The brain counts a frame captured after a command's `at` as
    /// showing it, even when the frame arrives before the acknowledgement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured: Option<f64>,
    /// The task id of the highest ledger step this client had RECEIVED
    /// before the capture started (issue #11). Recovery after an uncertain
    /// step unlocks only on a frame of the same task whose `after_step` is
    /// at least that step: causal ordering, never a clock comparison.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_task: Option<String>,
    /// The highest ledger step id this client had RECEIVED (not only
    /// applied) before the capture started, for `after_task`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_step: Option<String>,
    /// The delivery attempt of `after_step` this client had RECEIVED before
    /// the capture started. Missing in a stamp never unlocks recovery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_attempt: Option<u64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct CommandResult {
    pub cmd_id: String,
    pub ok: bool,
    pub at: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed: Option<Value>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct CommandResults {
    pub results: Vec<CommandResult>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum NackScope {
    UserInput,
    Escape,
    Permission,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct InputNack {
    pub scope: NackScope,
    pub cmd_ids: Vec<String>,
    pub released: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ConfirmReply {
    pub confirm_id: String,
    pub approved: bool,
}

/// `confirm.voice`: the client is listening for a spoken yes/no (or reports
/// its latest real output-level verdict for the open question).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ConfirmVoice {
    pub confirm_id: String,
    pub ready: bool,
    pub sound: Sound,
    /// Client-clock interval the peak-meter verdict covers, same clock as media `ts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound_from: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound_to: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ClientState {
    pub held: Vec<String>,
    /// The target's name when it is frontmost, else null: never another app's name.
    pub frontmost_app: Option<String>,
    pub pointer: Point,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drive_consent: Option<bool>,
    /// The focused element of the target (the app in front without one):
    /// role, name and dialog context, never a value. `after_cmd` is the last
    /// command that had run when it was read. Absent: nothing is focused or
    /// the client cannot tell (the brain then asks before Space or Return).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ax_focus: Option<brain::AxFocus>,
    /// While the client has held every frame for about 2 s (S8): why, at
    /// most 200 characters. The brain starts no turn until it is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames_held: Option<String>,
    /// Session clock time the hold began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames_held_since: Option<f64>,
    /// While the talk keys are held: the client's number of that push-to-talk
    /// recording (capability `open.launch.early`). The brain puts it on a
    /// task and an `open` it starts early from that recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub talk_recording: Option<u64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct AxElement {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// `Some(false)` for a disabled element; omitted when enabled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Title and text of the dialog, sheet or alert the element sits in
    /// (`Delete "Report 12"? This cannot be undone.`), for the brain's
    /// safety gate; omitted outside a dialog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialog: Option<String>,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AxElements {
    pub table: String,
    pub frame_seq: u32,
    pub frame: [u32; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elements: Option<Vec<AxElement>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unchanged: Option<bool>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AxResult {
    pub query_id: String,
    pub app: Option<String>,
    pub elements: Vec<AxElement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<[u32; 2]>,
    /// The answer to a query with `at`: the control under that point (never
    /// a value; `after_cmd` unused). None when nothing can be named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<brain::AxFocus>,
}

// ------------------------------------------------------------------ brain -> client

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SessionCreated {
    pub session: String,
    pub brain: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub decider: Option<String>,
    /// The brain accepts `routines.set` from this client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routines: Option<bool>,
    /// The brain accepts `local_routines.set`: routines of instant commands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_routines: Option<bool>,
    /// The brain listens for a name (`wake.start`) for this client. Without
    /// it the client never sends `wake.start` nor a wake stream (S20).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake: Option<bool>,
    /// The brain can test the name (`wake.test.start`), sent with `wake`.
    /// Without it the client never sends `wake.test.start` (S20).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_test: Option<bool>,
    /// The brain's speech-to-text spec. Absent from older brains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stt: Option<String>,
    /// Speech-to-text runs on this computer; Live is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_local: Option<bool>,
    /// The hosted services the brain's resolved config sends the screen,
    /// text or audio to (planner, safety check, speech-to-text). Empty when
    /// all stay on this computer; absent from older brains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipients: Option<Vec<String>>,
    /// The brain's half of the owner proof; the app compares it before it
    /// sends anything else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_proof: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LabelUpdated {
    pub label: String,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub display: Option<u32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ElementRef {
    pub table: String,
    pub n: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct WireCommand {
    pub cmd_id: String,
    pub line: String,
    #[serde(default)]
    pub seq: Option<u32>,
    #[serde(default)]
    pub frame_seq: Option<u32>,
    #[serde(default)]
    pub mode: Option<Mode>,
    #[serde(default)]
    pub target: Option<Target>,
    #[serde(default)]
    pub element: Option<ElementRef>,
    /// Only with a `copy X Y W H` line: the picture to put on the clipboard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<CopyImage>,
    /// Only on an `open` line in the launch step (capability `open.launch`):
    /// the person's own instant `open`, which the client opens for real.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<bool>,
    /// The task this line belongs to and the planner step it applies
    /// (issue #11): the exactly-once ledger. On a system line, `task_id` is
    /// instead the active built-in task's number. A command without a `step_id`
    /// runs as before, never ledgered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    /// True only on a re-sent step the brain knows failed; a failed step
    /// runs again only with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<bool>,
    /// Every delivery of a ledgered step is numbered by the brain: the first
    /// delivery of a step is 1, each later delivery of the same step goes up
    /// by one; a new step starts again at 1. The client stamps its frames
    /// with the highest (step, attempt) it had received before capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u64>,
    /// On the launch `open` of a task started early from a held push-to-talk
    /// recording: that recording's `client.state` `talk_recording`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<u64>,
}

/// `computer.commands` `image`: a region of the frame the brain cut, as PNG.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct CopyImage {
    /// base64 PNG
    pub png: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Commands {
    pub cmds: Vec<WireCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_seq: Option<u32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ConfirmRequest {
    pub confirm_id: String,
    #[serde(default)]
    pub cmd_id: Option<String>,
    pub summary: String,
    pub countdown_s: f64,
    /// Not a command: a request heard after the wake word while this
    /// computer played sound (or could not tell). Yes starts it (S17).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake: Option<bool>,
    /// The brain accepts a spoken yes/no for this question (not risky ones).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<bool>,
    /// The whole text when `summary` shows it clipped (B2 review, N4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// `confirm.done`: the brain resolved a question by voice; close it without
/// sending a `confirm.reply`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ConfirmDone {
    pub confirm_id: String,
    pub approved: bool,
}

/// What the model's words are, decided by the brain (`say.kind`). The
/// client never infers it from punctuation or the task title.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SayKind {
    /// A word while working: spoken, never a Copy/Insert card.
    Progress,
    /// A question back to the person: no card, starts follow-up listening.
    Question,
    /// The answer to a question the person asked: the Copy/Insert card.
    Answer,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Say {
    pub text: String,
    /// Heffy's own words, written with no model ("what can I say", the
    /// routine list, the clipboard notice). Never on a model's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<bool>,
    /// Decided by the brain: progress, question or answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<SayKind>,
    /// The task the words belong to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<i64>,
    /// On `kind: question`: the one open question its answer continues.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
}

impl From<&str> for Say {
    fn from(text: &str) -> Self {
        Say {
            text: text.to_string(),
            local: None,
            kind: None,
            task_id: None,
            question_id: None,
        }
    }
}

impl From<String> for Say {
    fn from(text: String) -> Self {
        Say {
            text,
            local: None,
            kind: None,
            task_id: None,
            question_id: None,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct VoiceActNow {
    pub text: String,
    pub origin: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ErrorEvent {
    pub code: String,
    pub message: String,
    /// Only on `audio` errors: the brain could not turn this recording into
    /// text with the speech service and speech models it has, so the app may
    /// try what it has on this computer (`speech_fallback` in the protocol).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech_fallback: Option<bool>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AxQuery {
    pub query_id: String,
    #[serde(default)]
    pub app: Option<String>,
    /// Name the control under this point instead of listing elements (S12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<AxPoint>,
}

/// A point in pixels of frame `frame_seq` (`ax.query` `at`).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct AxPoint {
    pub x: f64,
    pub y: f64,
    pub frame_seq: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TaskUpdated {
    pub task_id: Value,
    pub state: String,
    pub title: String,
    /// A list of strings or one string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Value>,
    /// A routine candidate the user may save (successful user tasks only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<Value>,
    /// `user` or `model`: the app's memory keeps only user tasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// The task ran on this computer with no model: `command` (an instant
    /// command), `routine` (a saved routine) or `answer` (Heffy's own answer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
    /// It typed where a password may be: never saved in a routine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<bool>,
    /// How it was planned, once started: `builtin` (an instant command) or
    /// `routine` (no model called for either), else the planner's provider
    /// spec. Absent from older brains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_by: Option<String>,
    /// A task started early from a held push-to-talk recording: that
    /// recording's `client.state` `talk_recording`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<u64>,
}

// The informational brain events below are decoded leniently (unknown
// fields ignored): a newer brain that adds a field must not end a session.

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SafetyOutcome {
    Allow,
    Confirm,
    Block,
}

/// `computer.safety.started` and `computer.safety.finished`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SafetyEvent {
    pub cmd_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<SafetyOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Only on `computer.safety.started` for a line that acts at a point:
    /// where it will act, in pixels of frame `frame_seq` (feedback only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<SafetyTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_seq: Option<u32>,
    /// Only on a second `computer.safety.finished` for a line that sent a
    /// target but was not sent after all: the overlay goes back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn: Option<bool>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SafetyTarget {
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<u32>,
}

/// Latency of one command, in milliseconds per stage.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ClockReport {
    pub cmd_id: String,
    #[serde(default)]
    pub obs: Option<f64>,
    #[serde(default)]
    pub net: Option<f64>,
    #[serde(default)]
    pub inf: Option<f64>,
    #[serde(default)]
    pub line: Option<f64>,
    #[serde(default)]
    pub disp: Option<f64>,
    #[serde(default)]
    pub app: Option<f64>,
    #[serde(default)]
    pub fb: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InkShape {
    Circle,
    Rect,
    Arrow,
    Line,
    Text,
    Clear,
}

/// `ink.draw`: a short-lived mark; `params` are frame pixels (x, y, w, h or r, text).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct InkDraw {
    pub shape: InkShape,
    pub params: serde_json::Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_ms: Option<u64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LiveState {
    pub on: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `wake.start`: listen for the name. Until the brain hears it, the
/// microphone stream reaches only its local detector (no speech-to-text, no
/// cloud, nothing written, at most 1.5 s kept).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WakeStart {
    /// One name: 3 to 20 Latin or Cyrillic letters, not only everyday words.
    pub words: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitivity: Option<WakeSensitivity>,
    /// Seconds of silence before the conversation closes; zero disables it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub talk_idle_s: Option<u32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum WakeSensitivity {
    Low,
    #[default]
    Normal,
    High,
}

impl WakeSensitivity {
    pub fn parse(s: &str) -> Option<WakeSensitivity> {
        match s {
            "low" => Some(WakeSensitivity::Low),
            "normal" => Some(WakeSensitivity::Normal),
            "high" => Some(WakeSensitivity::High),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            WakeSensitivity::Low => "low",
            WakeSensitivity::Normal => "normal",
            WakeSensitivity::High => "high",
        }
    }
}

/// Whether this computer itself played sound while the name and the
/// request after it were heard (`wake.sound`, S17).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Sound {
    /// Nothing played while the request was heard.
    Silent,
    /// Something played while the request was heard.
    Playing,
    /// The client could not tell: as `Playing`.
    Unknown,
}

/// `wake.sound`: sent after `wake.ended {heard: true}`.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WakeSound {
    pub sound: Sound,
}

/// `wake.state`: the answer to `wake.start` / `wake.stop`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct WakeState {
    pub on: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word: Option<String>,
    /// How the detector spells the name ("HEH-fee", "хеффи").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard_as: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `wake.detected`: the name was heard or a further command is ready.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct WakeDetected {
    pub word: String,
    pub at: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follow: bool,
}

/// `wake.ended`: the request after the name ended (`heard`: it is being transcribed).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WakeEnded {
    pub heard: bool,
}

/// `talk.state`: whether the conversation is open and its silence timer.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TalkState {
    pub open: bool,
    pub idle_s: u32,
    pub left_s: f64,
    pub reason: String,
}

/// `wake.test.start`: listen for the name for 10 s and say whether it was
/// heard (Settings > Voice). The microphone opens only on
/// `wake.test.state {on: true}`; nothing is kept, transcribed or started.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WakeTestStart {
    pub words: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitivity: Option<WakeSensitivity>,
}

/// `wake.test.state`: the answer to `wake.test.start`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct WakeTestState {
    pub on: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `wake.test.level`: the meter during a test (dBFS, and whether the
/// detector's level gate is open).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct WakeTestLevel {
    pub db: f64,
    pub open: bool,
}

/// `wake.test.result`: `message` is the headline ("Heard you." or "Did not
/// hear the name."), `hint_text` the one line under it (absent when heard).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct WakeTestResult {
    pub heard: bool,
    /// none, quiet, close, close_high, higher, say or no_audio.
    pub hint: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint_text: Option<String>,
    pub level_db: f64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Speaker {
    User,
    Agent,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LiveTranscript {
    pub role: Speaker,
    pub text: String,
    #[serde(rename = "final", default, skip_serializing_if = "Option::is_none")]
    pub is_final: Option<bool>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LiveActivity {
    pub who: Speaker,
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupted: Option<bool>,
}

/// A decoded brain event. `Other` is an informational event (safety, ink,
/// clock, live) whose data did not decode: it is skipped rather than ending
/// the session, since nothing the client does depends on it.
#[derive(Debug, Clone, PartialEq)]
pub enum BrainEvent {
    SessionCreated(SessionCreated),
    Label(LabelUpdated),
    Commands(Commands),
    ConfirmRequest(ConfirmRequest),
    ConfirmDone(ConfirmDone),
    Say(Say),
    Error(ErrorEvent),
    AxQuery(AxQuery),
    TaskUpdated(TaskUpdated),
    SafetyStarted(SafetyEvent),
    SafetyFinished(SafetyEvent),
    Ink(InkDraw),
    Clock(ClockReport),
    LiveState(LiveState),
    LiveTranscript(LiveTranscript),
    LiveActivity(LiveActivity),
    WakeState(WakeState),
    WakeDetected(WakeDetected),
    WakeEnded(WakeEnded),
    TalkState(TalkState),
    VoiceActNow(VoiceActNow),
    WakeTestState(WakeTestState),
    WakeTestLevel(WakeTestLevel),
    WakeTestResult(WakeTestResult),
    Other(String),
}

impl BrainEvent {
    pub fn parse(text: &str) -> Result<BrainEvent, String> {
        let env: Envelope = serde_json::from_str(text).map_err(|e| format!("bad envelope: {e}"))?;
        fn data<T: serde::de::DeserializeOwned>(env: &Envelope) -> Result<T, String> {
            serde_json::from_value(env.data.clone()).map_err(|e| format!("bad {} data: {e}", env.kind))
        }
        fn lenient<T: serde::de::DeserializeOwned>(env: &Envelope, wrap: fn(T) -> BrainEvent) -> BrainEvent {
            data(env).map_or_else(|_| BrainEvent::Other(env.kind.clone()), wrap)
        }
        Ok(match env.kind.as_str() {
            ev::SESSION_CREATED => BrainEvent::SessionCreated(data(&env)?),
            ev::LABEL_UPDATED => BrainEvent::Label(data(&env)?),
            ev::COMMANDS => {
                let mut batch: Commands = data(&env)?;
                // As on Swift, the batch supplies only missing frame references.
                // The session still handles legacy seq and validates the mapping.
                if let Some(seq) = batch.frame_seq {
                    for cmd in &mut batch.cmds {
                        cmd.frame_seq.get_or_insert(seq);
                    }
                }
                BrainEvent::Commands(batch)
            }
            ev::CONFIRM_REQUEST => BrainEvent::ConfirmRequest(data(&env)?),
            ev::CONFIRM_DONE => BrainEvent::ConfirmDone(data(&env)?),
            ev::SAY => BrainEvent::Say(data(&env)?),
            ev::ERROR => BrainEvent::Error(data(&env)?),
            ev::AX_QUERY => BrainEvent::AxQuery(data(&env)?),
            ev::TASK_UPDATED => BrainEvent::TaskUpdated(data(&env)?),
            ev::SAFETY_STARTED => lenient(&env, BrainEvent::SafetyStarted),
            ev::SAFETY_FINISHED => lenient(&env, BrainEvent::SafetyFinished),
            ev::INK_DRAW => lenient(&env, BrainEvent::Ink),
            ev::CLOCK_REPORT => lenient(&env, BrainEvent::Clock),
            ev::LIVE_STATE => lenient(&env, BrainEvent::LiveState),
            ev::LIVE_TRANSCRIPT => lenient(&env, BrainEvent::LiveTranscript),
            ev::LIVE_ACTIVITY => lenient(&env, BrainEvent::LiveActivity),
            ev::WAKE_STATE => lenient(&env, BrainEvent::WakeState),
            ev::WAKE_DETECTED => lenient(&env, BrainEvent::WakeDetected),
            ev::VOICE_ACT_NOW => lenient(&env, BrainEvent::VoiceActNow),
            ev::WAKE_ENDED => lenient(&env, BrainEvent::WakeEnded),
            ev::TALK_STATE => lenient(&env, BrainEvent::TalkState),
            ev::WAKE_TEST_STATE => lenient(&env, BrainEvent::WakeTestState),
            ev::WAKE_TEST_LEVEL => lenient(&env, BrainEvent::WakeTestLevel),
            ev::WAKE_TEST_RESULT => lenient(&env, BrainEvent::WakeTestResult),
            other if BRAIN_TO_CLIENT.contains(&other) => BrainEvent::Other(other.to_string()),
            other => return Err(format!("unknown event {other}")),
        })
    }
}

/// One client envelope as JSON text.
pub fn encode(kind: &str, session: Option<&str>, ts: f64, id: u64, data: &impl Serialize) -> String {
    let env = Envelope {
        kind: kind.to_string(),
        id: Some(format!("evt_{id:016x}")),
        session: session.map(str::to_string),
        ts,
        data: serde_json::to_value(data).expect("payload serializes"),
    };
    serde_json::to_string(&env).expect("envelope serializes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_use_wire_names() {
        assert_eq!(serde_json::to_string(&Mode::DryRun).unwrap(), "\"dry-run\"");
        assert_eq!(Mode::parse("drive"), Some(Mode::Drive));
        assert_eq!(Mode::default(), Mode::DryRun);
        assert_eq!(serde_json::to_string(&Mode::Guide).unwrap(), "\"guide\"");
        assert_eq!(Mode::parse("guide"), Some(Mode::Guide));
        assert!(Mode::Guide.posts_nothing() && Mode::DryRun.posts_nothing() && !Mode::Background.posts_nothing());
    }

    #[test]
    fn platform_comes_from_the_client_binary() {
        assert_eq!(platform_of("heffy-windows/0.1"), Some("windows"));
        assert_eq!(platform_of("heffy-linux/0.1"), Some("linux"));
        assert_eq!(platform_of("heffy-test/0.1"), None);
        assert_eq!(platform_of("heffy-windows-evil/0.1"), None);
        assert!(PLATFORMS.contains(&"windows"));
    }

    #[test]
    fn parses_commands_and_rejects_unknown_events() {
        let text = r#"{"type":"computer.commands","id":"e","session":"s","ts":1,
            "data":{"cmds":[{"cmd_id":"c1","line":"click 10 20","seq":3,"frame_seq":3,"mode":"dry-run",
            "target":{"x":10,"y":20,"display":1}}]}}"#;
        match BrainEvent::parse(text).unwrap() {
            BrainEvent::Commands(c) => {
                assert_eq!(c.cmds[0].mode, Some(Mode::DryRun));
                assert_eq!(c.cmds[0].target.unwrap().display, Some(1));
            }
            other => panic!("{other:?}"),
        }
        assert!(BrainEvent::parse(r#"{"type":"nope","data":{}}"#).is_err());
        match BrainEvent::parse(r#"{"type":"clock.report","data":{"cmd_id":"c","obs":1.5}}"#).unwrap() {
            BrainEvent::Clock(c) => assert_eq!((c.cmd_id.as_str(), c.obs), ("c", Some(1.5))),
            other => panic!("{other:?}"),
        }
        // A malformed informational event is skipped, never fatal.
        assert_eq!(
            BrainEvent::parse(r#"{"type":"live.state","data":{"on":"yes"}}"#).unwrap(),
            BrainEvent::Other("live.state".into())
        );
        // A newer brain's extra field does not break a live event.
        assert!(matches!(
            BrainEvent::parse(r#"{"type":"live.activity","data":{"who":"agent","active":true,"new":1}}"#).unwrap(),
            BrainEvent::LiveActivity(LiveActivity { active: true, .. })
        ));
    }
}
