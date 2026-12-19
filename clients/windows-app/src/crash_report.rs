//! Opt-in anonymous crash reports (issue #16, ADR 0003, server/crash-reports).
//!
//! A report has exactly six string fields: `app_version`, `os_build`, `arch`,
//! `error_code`, `stack` and a random `report_id`. The stack is made only of
//! sanitized stack frames (module path, symbol and optional offset), never a
//! panic message, brain output or any other raw text. Nothing else is ever
//! read or added: never screen, voice, typed text or settings.
//!
//! Reports are sent only after the person turns crash reports on in setup or
//! in Settings > Privacy (off by default, sealed in the protected copy).
//! The controller owns one in-process switch (`AtomicBool`): the sender reads
//! only that switch and the in-memory "Keep it on this PC" choice the UI
//! shows. The switch turns on only after a successful protected opt-in write
//! in this session; revoking turns it off at once, writes an unsealed
//! `crash-reports.revoked` marker in the data dir so the next start stays off
//! even when the protected write fails or is skipped, and cancels any
//! request in flight (closing its WinHTTP request handle on Windows).
//! A single background queue thread owns every send, and one claim per
//! report id per session keeps the startup flush and a crash job from both
//! POSTing the same report. Before a POST the attempt count is persisted, so
//! a fatal exit after a POST never loses it. Off: a crash writes only a
//! local redacted report under `%LOCALAPPDATA%\Heffy\crash-reports\local.json`
//! and makes no request. On: the report is written under
//! `crash-reports\pending\` and one POST goes to `https://<CRASH_HOST>/v1/crash`
//! (HTTPS only, no proxy, no redirects, TLS 1.2/1.3). A failed send is silent
//! and retried at the next start, at most [`MAX_ATTEMPTS`] tries in all, then
//! dropped. Turning the switch off clears waiting reports and stops any
//! queued or in-flight send.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

/// The authoritative host allowlist shared with `src/heffy/safety/egress.py`:
/// one JSON file in the repo, read by Python and embedded here.
pub const EGRESS_HOSTS_JSON: &str = include_str!("../../../src/heffy/safety/egress_hosts.json");
/// The one endpoint path of the crash-report Worker.
pub const CRASH_PATH: &str = "/v1/crash";
/// Unsealed marker in the data dir making the next start stay off after a
/// revocation, even when the protected copy still says on.
pub const REVOKED_MARKER: &str = "crash-reports.revoked";
/// Unsealed record in the data dir that only a successful opt-in creates.
/// Startup turns uploads on only when the protected copy says on AND this
/// file holds exactly [`OPTIN_ON`] bytes (and no revocation marker is present).
pub const OPTIN_FILE: &str = "crash-reports.optin";
/// The exact content a successful opt-in writes to the unsealed opt-in file.
pub const OPTIN_ON: &[u8] = b"on\n";
/// What a revocation overwrites the opt-in file with when deleting it fails.
pub const OPTIN_OFF: &[u8] = b"off\n";
/// Tries in all (the send on the crash plus retries at the next starts).
pub const MAX_ATTEMPTS: u32 = 3;
/// The server refuses bodies over 64 KB; the serialized body stays under it.
pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// Upper bound on stack frames in one report and on one frame's length.
pub const MAX_FRAMES: usize = 64;
pub const MAX_FRAME_CHARS: usize = 160;
const REPORTS_DIR: &str = "crash-reports";
const PENDING_DIR: &str = "pending";
const LOCAL_REPORT: &str = "local.json";
const MARK: &str = "[redacted]";
const USER: &str = "[user]";

/// One crash report: exactly the six fields the Worker accepts. Every value
/// is a string, there are no extras, and the struct denies unknown fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrashReport {
    pub app_version: String,
    pub os_build: String,
    pub arch: String,
    pub error_code: String,
    pub stack: String,
    pub report_id: String,
}

/// A report waiting locally to be sent, with how many tries were persisted so far.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    report: CrashReport,
    attempts: u32,
}

/// One HTTP attempt's cancellation token. The attempt registers itself in the
/// shared in-flight slot after opening its request handle and before reading
/// the consent switch. Revocation stores consent off first, then takes the
/// slot and cancels the attempt: the Windows transport closes its registered
/// WinHTTP request handle (aborting a send already in progress) and an
/// injected transport sees the flag through [`wait_cancelled`](Cancel::wait_cancelled).
pub(crate) struct Cancel {
    switch: Arc<SwitchState>,
    state: Mutex<CancelState>,
    signal: Condvar,
}

struct CancelState {
    cancelled: bool,
    /// The registered request handle as an address (`*mut c_void` is not Send).
    #[cfg(windows)]
    handle: Option<usize>,
}

impl Cancel {
    fn new(switch: Arc<SwitchState>) -> Self {
        Self {
            switch,
            state: Mutex::new(CancelState {
                cancelled: false,
                #[cfg(windows)]
                handle: None,
            }),
            signal: Condvar::new(),
        }
    }

    /// Registers this attempt (and its opened request handle on Windows) in
    /// the shared slot. Returns false when revocation already cancelled it.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn register(self: &Arc<Self>, handle: Option<usize>) -> bool {
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut state = lock(&self.state);
        if state.cancelled {
            return false;
        }
        #[cfg(windows)]
        if let Some(handle) = handle {
            state.handle = Some(handle);
        }
        #[cfg(not(windows))]
        let _ = handle;
        drop(state);
        *lock(&self.switch.current) = Some(self.clone());
        true
    }

    #[cfg(windows)]
    fn register_handle(self: &Arc<Self>, handle: WinHandle) -> bool {
        self.register(Some(handle as usize))
    }

    #[cfg(test)]
    fn register_in_flight(self: &Arc<Self>) -> bool {
        self.register(None)
    }

    /// Reads the session consent switch (SeqCst) for the final check right
    /// before the send starts. Called after the handle is registered.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn consent_on(&self) -> bool {
        self.switch.allowed()
    }

    fn unregister(&self) {
        let mut current = lock(&self.switch.current);
        if current
            .as_ref()
            .is_some_and(|c| std::ptr::eq(c.as_ref(), self as *const Cancel))
        {
            *current = None;
        }
    }

    fn is_cancelled(&self) -> bool {
        lock(&self.state).cancelled
    }

    /// Blocks the calling transport until revocation cancels this attempt or
    /// `timeout` passes; true when it was cancelled.
    #[cfg(test)]
    #[allow(dead_code)]
    fn wait_cancelled(&self, timeout: std::time::Duration) -> bool {
        let mut state = lock(&self.state);
        let deadline = std::time::Instant::now() + timeout;
        while !state.cancelled {
            let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) else {
                break;
            };
            let (guard, result) = self.signal.wait_timeout(state, left).unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() {
                break;
            }
        }
        state.cancelled
    }

    fn cancel(&self) {
        let mut state = lock(&self.state);
        state.cancelled = true;
        #[cfg(windows)]
        let handle = state.handle.take();
        self.signal.notify_all();
        drop(state);
        #[cfg(windows)]
        if let Some(handle) = handle {
            // SAFETY: the handle was attached to this attempt and is not closed elsewhere.
            unsafe { close_win_handle(handle as WinHandle) };
        }
    }

    #[cfg(windows)]
    fn take_handle(&self) -> Option<WinHandle> {
        lock(&self.state).handle.take().map(|handle| handle as WinHandle)
    }
}

#[derive(Deserialize)]
struct EgressHosts {
    crash_reports: Vec<String>,
}

/// The crash-report hosts from the one shared allowlist file
/// (`src/heffy/safety/egress_hosts.json`, embedded above).
pub fn crash_hosts() -> Vec<String> {
    serde_json::from_str::<EgressHosts>(EGRESS_HOSTS_JSON)
        .map(|hosts| {
            hosts
                .crash_reports
                .into_iter()
                .filter(|host| !host.trim().is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// The single crash-report host from the shared allowlist, if there is one.
pub fn crash_host() -> Option<String> {
    let mut hosts = crash_hosts();
    if hosts.len() == 1 { hosts.pop() } else { None }
}

/// True only for a host in the one shared allowlist (case-insensitive).
pub fn allowed_host(host: &str) -> bool {
    !host.is_empty() && crash_hosts().iter().any(|listed| host.eq_ignore_ascii_case(listed))
}

/// The controller-owned in-process consent switch and the in-memory
/// "Keep it on this PC" choice the UI shows. The sender reads only these.
struct SwitchState {
    opted_in: AtomicBool,
    keep_on_pc: AtomicBool,
    /// The shared in-flight slot: the attempt whose request handle has been
    /// registered. Revocation takes it (without waiting) and closes the handle.
    current: Mutex<Option<Arc<Cancel>>>,
    /// Report ids already owned by a send in this session.
    claimed: Mutex<Vec<String>>,
}

impl SwitchState {
    fn new(opted_in: bool, keep_on_pc: bool) -> Self {
        Self {
            opted_in: AtomicBool::new(opted_in),
            keep_on_pc: AtomicBool::new(keep_on_pc),
            current: Mutex::new(None),
            claimed: Mutex::new(Vec::new()),
        }
    }

    fn allowed(&self) -> bool {
        self.opted_in.load(Ordering::SeqCst) && !self.keep_on_pc.load(Ordering::SeqCst)
    }
}

type TransportFn = Arc<dyn Fn(&str, &Arc<Cancel>) -> Result<u16, String> + Send + Sync>;

#[derive(Clone)]
struct Runtime {
    transport: TransportFn,
    state: Arc<SwitchState>,
    /// The test thread that installed this runtime. Controller writes from
    /// other (parallel) test threads keep to the production switch.
    owner: std::thread::ThreadId,
}

/// Tests install a runtime here; production leaves it empty and uses the one
/// production switch and the WinHTTP transport.
static RUNTIME_OVERRIDE: Mutex<Option<Runtime>> = Mutex::new(None);
static PROD_STATE: OnceLock<Arc<SwitchState>> = OnceLock::new();

fn current_state() -> Arc<SwitchState> {
    if let Some(r) = lock(&RUNTIME_OVERRIDE).as_ref() {
        return r.state.clone();
    }
    PROD_STATE
        .get_or_init(|| Arc::new(SwitchState::new(false, true)))
        .clone()
}

/// The switch the controller writes: an installed test runtime only on the
/// thread that installed it, so controllers created by other parallel tests
/// cannot change that test's switch.
fn controller_state() -> Arc<SwitchState> {
    if let Some(r) = lock(&RUNTIME_OVERRIDE).as_ref()
        && r.owner == std::thread::current().id()
    {
        return r.state.clone();
    }
    PROD_STATE
        .get_or_init(|| Arc::new(SwitchState::new(false, true)))
        .clone()
}

fn current_transport() -> TransportFn {
    if let Some(r) = lock(&RUNTIME_OVERRIDE).as_ref() {
        return r.transport.clone();
    }
    Arc::new(send_https)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The controller mirrors the UI's in-memory "Keep it on this PC" choice
/// here. The sender never reads a previously saved provider.
pub fn set_offline(on_this_pc: bool) {
    controller_state().keep_on_pc.store(on_this_pc, Ordering::SeqCst);
}

/// The controller calls this only after a successful protected opt-in write
/// in this session: the unsealed opt-in file is written, the revocation
/// marker goes and the switch turns on. If the opt-in file cannot be written
/// the switch stays off and the next start needs a fresh successful opt-in.
pub fn arm(local_dir: &Path, data_dir: &Path) {
    let _ = std::fs::create_dir_all(data_dir);
    let recorded = crate::settings::write_atomic(&optin_file(data_dir), OPTIN_ON).is_ok();
    if recorded {
        let _ = std::fs::remove_file(revoked_marker(data_dir));
    }
    let state = controller_state();
    state.opted_in.store(recorded, Ordering::SeqCst);
    if recorded {
        wake_flush(local_dir);
    }
}

/// Turns the in-flight opt-in file off for the next start: delete it first;
/// if the delete fails, truncate/overwrite it with [`OPTIN_OFF`] (which
/// startup treats as off). True when either succeeded.
fn neutralize_optin(path: &Path) -> bool {
    #[cfg(test)]
    let skip_delete = test_support::optin_delete_fails();
    #[cfg(not(test))]
    let skip_delete = false;
    if !skip_delete {
        match std::fs::remove_file(path) {
            Ok(()) => return true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
            Err(_) => {}
        }
    }
    std::fs::write(path, OPTIN_OFF).is_ok()
}

/// The controller calls this the moment the person revokes, before any
/// protected write is attempted. The in-process consent switch turns off
/// first (SeqCst); then the shared in-flight slot is taken and any registered
/// request handle is closed, which aborts a send in progress without waiting
/// for it; then the waiting queue is cleared. For the next start the unsealed
/// opt-in file is deleted (or, if the delete fails, overwritten with "off")
/// and the revocation marker is written in the data dir; the controller then
/// writes the protected copy. Any one of those succeeding keeps the next
/// start off. Returns true when the opt-in file or the marker is off on disk.
pub fn revoke(local_dir: &Path, data_dir: &Path) -> bool {
    let state = controller_state();
    // Store consent off FIRST: a worker that reads it after this line stops.
    state.opted_in.store(false, Ordering::SeqCst);
    // Take the shared slot (no waiting on the worker) and close its handle.
    let current = lock(&state.current).take();
    if let Some(cancel) = current {
        cancel.cancel();
    }
    // Revocation itself clears the waiting queue; failed sends never do.
    clear_pending(local_dir);
    let _ = std::fs::create_dir_all(data_dir);
    let optin_off = neutralize_optin(&optin_file(data_dir));
    let marker = std::fs::write(revoked_marker(data_dir), b"revoked\n").is_ok();
    optin_off || marker
}

/// The unsealed marker that makes the next start stay off after a revocation.
pub fn revoked_marker(data_dir: &Path) -> PathBuf {
    data_dir.join(REVOKED_MARKER)
}

/// True when the data dir carries the revocation marker file.
pub fn revocation_marked(data_dir: &Path) -> bool {
    revoked_marker(data_dir).is_file()
}

/// The unsealed file only a successful opt-in creates.
pub fn optin_file(data_dir: &Path) -> PathBuf {
    data_dir.join(OPTIN_FILE)
}

/// True only when the unsealed opt-in file holds exactly the content a
/// successful opt-in writes ([`OPTIN_ON`]); anything else (missing, "off",
/// truncated or edited) counts as off.
pub fn optin_recorded(data_dir: &Path) -> bool {
    std::fs::read(optin_file(data_dir)).is_ok_and(|bytes| bytes == OPTIN_ON)
}

/// Whether a start may turn crash reports on: the protected copy says on,
/// there is no revocation marker, and the unsealed opt-in record exists.
pub fn startup_allowed(data_dir: &Path, protected_on: bool) -> bool {
    protected_on && !revocation_marked(data_dir) && optin_recorded(data_dir)
}

/// Installs Heffy's panic hook: the frame-only report is recorded before the
/// previous hook prints the panic as before. No panic message is recorded.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let frames = current_panic_frames();
            record_crash("rust_panic", &frames);
        }));
        previous(info);
    }));
}

fn current_panic_frames() -> Vec<String> {
    // A backtrace is best effort; a panic while capturing it never escapes.
    let text = std::panic::catch_unwind(|| std::backtrace::Backtrace::force_capture().to_string()).unwrap_or_default();
    frames_from_backtrace(&text)
}

/// Keeps only frame metadata lines (`<module>::<symbol>...`) from a Rust
/// backtrace. Message lines, source paths and locations are discarded.
pub fn frames_from_backtrace(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("at ") {
            continue;
        }
        let Some((number, rest)) = trimmed.split_once(": ") else {
            continue;
        };
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Some(frame) = sanitize_frame(rest) {
            if out.last().map(String::as_str) != Some(frame.as_str()) {
                out.push(frame);
            }
            if out.len() >= MAX_FRAMES {
                break;
            }
        }
    }
    out
}

/// A stack frame is module path + symbol (and an optional `+0x` offset):
/// ASCII identifier characters and `::`, never spaces, paths or quotes.
fn sanitize_frame(raw: &str) -> Option<String> {
    let redacted = redact(raw.trim());
    let cleaned: String = redacted
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "_:<>$.+&-".contains(*c))
        .take(MAX_FRAME_CHARS)
        .collect();
    if cleaned.len() < 3
        || !cleaned.contains("::")
        || !cleaned.bytes().any(|b| b.is_ascii_alphabetic())
        || !valid_frame_line(&cleaned)
    {
        return None;
    }
    Some(cleaned)
}

fn valid_frame_line(line: &str) -> bool {
    !line.is_empty()
        && line.len() <= MAX_FRAME_CHARS
        && line
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_:<>$.+&-".contains(&b))
        && line.contains("::")
        && line.bytes().any(|b| b.is_ascii_alphabetic())
        && redact(line) == line
}

/// The controller's start call: sets the session switch on only when the
/// protected copy says on, no revocation marker is in the data dir, and the
/// unsealed opt-in file only a successful opt-in creates is present.
/// Off clears any waiting report; on wakes the queue thread to retry them.
pub fn start(local_dir: &Path, data_dir: &Path, opted_in: bool) {
    let state = controller_state();
    let armed = startup_allowed(data_dir, opted_in);
    // A new start begins a fresh session for the per-report-id claims.
    lock(&state.claimed).clear();
    state.opted_in.store(armed, Ordering::SeqCst);
    let current = lock(&state.current).take();
    if let Some(cancel) = current {
        cancel.cancel();
    }
    if state.allowed() {
        wake_flush(local_dir);
    } else {
        clear_pending(local_dir);
    }
}

fn wake_flush(local_dir: &Path) {
    submit(Job::Flush, Some(local_dir.to_path_buf()), false);
}

/// Records a crash of the app (panic hook). Writes the local report; when
/// the switch is on (armed by the controller after a successful protected
/// opt-in) and "Keep it on this PC" is not active, writes it to the pending
/// folder and sends it once through the one queue thread.
pub fn record_crash(error_code: &str, frames: &[String]) {
    record_crash_at(&crate::settings::local_dir(), error_code, frames);
}

/// The same record step for an explicit local data folder (the brain host
/// passes the folder its log lives in, so tests stay in their temp folder).
pub(crate) fn record_crash_at(local_dir: &Path, error_code: &str, frames: &[String]) {
    let report = build_report(error_code, frames);
    if current_state().allowed() {
        match write_pending_if_allowed(local_dir, &report, 0) {
            Ok(path) => submit(Job::Deliver, Some(path), true),
            Err(_) => {
                let _ = write_local_report(local_dir, &report);
            }
        }
    } else {
        let _ = write_local_report(local_dir, &report);
        clear_pending(local_dir);
    }
}

/// Records a brain that exited with a nonzero code. Only the error code and
/// one synthetic frame location are kept: the brain's output is never read
/// into a report.
pub fn record_brain_exit(local_dir: &Path, code: i32) {
    let Some(error_code) = brain_error_code(code) else {
        return;
    };
    let frame = format!("heffy_brain::process_exit+0x{:x}", code.unsigned_abs());
    record_crash_at(local_dir, &error_code, &[frame]);
}

fn brain_error_code(code: i32) -> Option<String> {
    if code == 0 {
        None
    } else if code > 0 {
        Some(format!("brain_exit_{code}"))
    } else {
        Some("brain_exit".into())
    }
}

/// Builds the six-field report from an error code and stack frames. Only
/// sanitized frames enter `stack`; every field is checked against the exact
/// schema the Worker and the dispatch validator accept.
pub fn build_report(error_code: &str, frames: &[String]) -> CrashReport {
    let mut stack_frames: Vec<String> = Vec::new();
    for frame in frames {
        if let Some(clean) = sanitize_frame(frame) {
            if stack_frames.last().map(String::as_str) != Some(clean.as_str()) {
                stack_frames.push(clean);
            }
            if stack_frames.len() >= MAX_FRAMES {
                break;
            }
        }
    }
    let report = CrashReport {
        app_version: clean_app_version(env!("CARGO_PKG_VERSION")),
        os_build: clean_os_build(&os_build()),
        arch: clean_arch(std::env::consts::ARCH),
        error_code: clean_error_code(error_code),
        stack: stack_frames.join("\n"),
        report_id: new_report_id(),
    };
    cap_report(report)
}

fn clean_app_version(v: &str) -> String {
    let cleaned: String = redact(v)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || ".+-".contains(*c))
        .take(32)
        .collect();
    if valid_version(&cleaned) {
        cleaned
    } else {
        "0.0.0".into()
    }
}

fn clean_os_build(v: &str) -> String {
    let cleaned: String = redact(v)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || ". ".contains(*c))
        .take(48)
        .collect();
    let trimmed = cleaned.trim().to_string();
    if valid_os_build(&trimmed) {
        trimmed
    } else {
        "Windows".into()
    }
}

fn clean_arch(v: &str) -> String {
    let cleaned: String = v
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "_/-".contains(*c))
        .take(16)
        .collect();
    if valid_arch(&cleaned) {
        cleaned
    } else {
        "unknown".into()
    }
}

fn clean_error_code(v: &str) -> String {
    let cleaned: String = v
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
        .take(64)
        .collect();
    if valid_error_code(&cleaned) {
        cleaned
    } else {
        "unknown".into()
    }
}

/// Keeps the serialized JSON body at or under [`MAX_BODY_BYTES`], counting
/// escaping and field overhead exactly, by dropping whole frames first.
fn cap_report(mut report: CrashReport) -> CrashReport {
    while serialized_len(&report) > MAX_BODY_BYTES {
        if let Some(cut) = report.stack.rfind('\n') {
            report.stack.truncate(cut);
        } else if report.stack.is_empty() {
            break;
        } else {
            let cut = report.stack.char_indices().next_back().map_or(0, |(i, _)| i);
            report.stack.truncate(cut);
        }
    }
    report
}

fn serialized_len(report: &CrashReport) -> usize {
    serde_json::to_string(report).map_or(usize::MAX, |s| s.len())
}

// ---------------------------------------------------------------- schema

fn valid_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 32
        && v.as_bytes()[0].is_ascii_digit()
        && v.bytes().all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
        && v.bytes().any(|b| b == b'.')
}

fn valid_os_build(v: &str) -> bool {
    if v == "Windows" {
        return true;
    }
    if v.len() > 48 {
        return false;
    }
    let Some((ver, build)) = v.split_once(" build ") else {
        return false;
    };
    !ver.is_empty()
        && ver.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && ver.bytes().next().is_some_and(|b| b.is_ascii_digit())
        && !build.is_empty()
        && build.len() <= 10
        && build.bytes().all(|b| b.is_ascii_digit())
}

fn valid_arch(v: &str) -> bool {
    matches!(
        v,
        "x86_64"
            | "aarch64"
            | "x86"
            | "arm"
            | "riscv64"
            | "powerpc64"
            | "s390x"
            | "loongarch64"
            | "mips"
            | "mips64"
            | "unknown"
    )
}

fn valid_error_code(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.as_bytes()[0].is_ascii_lowercase()
        && v.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn valid_report_id(v: &str) -> bool {
    is_uuid_v4(v)
}

fn is_uuid_v4(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}

fn valid_stack(stack: &str) -> bool {
    if stack.is_empty() {
        return true;
    }
    let lines: Vec<&str> = stack.lines().collect();
    !lines.is_empty()
        && lines.len() <= MAX_FRAMES
        && stack.len() <= MAX_FRAMES * (MAX_FRAME_CHARS + 1)
        && lines.iter().all(|l| valid_frame_line(l))
}

/// The exact report schema checked right before a queued report is sent.
pub fn valid_report(r: &CrashReport) -> bool {
    valid_version(&r.app_version)
        && r.app_version == redact(&r.app_version)
        && valid_os_build(&r.os_build)
        && r.os_build == redact(&r.os_build)
        && valid_arch(&r.arch)
        && valid_error_code(&r.error_code)
        && valid_report_id(&r.report_id)
        && valid_stack(&r.stack)
        && serialized_len(r) <= MAX_BODY_BYTES
}

// ------------------------------------------------------------------ storage

fn reports_dir(local_dir: &Path) -> PathBuf {
    local_dir.join(REPORTS_DIR)
}

fn pending_dir(local_dir: &Path) -> PathBuf {
    reports_dir(local_dir).join(PENDING_DIR)
}

/// Serializes queue mutation against revocation: clearing waiting reports,
/// persisting an attempt and creating a pending file never interleave.
static QUEUE_LOCK: Mutex<()> = Mutex::new(());

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    crate::settings::write_atomic(path, &bytes)
}

fn write_local_report(local_dir: &Path, report: &CrashReport) -> Result<(), String> {
    write_json_atomic(&reports_dir(local_dir).join(LOCAL_REPORT), report)
}

#[cfg(test)]
fn write_pending(local_dir: &Path, report: &CrashReport, attempts: u32) -> Result<PathBuf, String> {
    let _q = lock(&QUEUE_LOCK);
    write_pending_locked(local_dir, report, attempts)
}

/// Records a crash only while the switch is still on, under the queue lock
/// that revocation takes when it clears the queue: a report written just
/// before revocation is cleared, one considered after it is never written.
fn write_pending_if_allowed(local_dir: &Path, report: &CrashReport, attempts: u32) -> Result<PathBuf, String> {
    let _q = lock(&QUEUE_LOCK);
    if !current_state().allowed() {
        return Err("crash reports are off".into());
    }
    write_pending_locked(local_dir, report, attempts)
}

fn write_pending_locked(local_dir: &Path, report: &CrashReport, attempts: u32) -> Result<PathBuf, String> {
    let dir = pending_dir(local_dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.json", report.report_id));
    write_json_atomic(
        &path,
        &Pending {
            report: report.clone(),
            attempts,
        },
    )?;
    Ok(path)
}

fn pending_files(local_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(pending_dir(local_dir)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    files.sort();
    files
}

/// Removes every waiting report; the local-only report is left alone.
pub fn clear_pending(local_dir: &Path) {
    let _q = lock(&QUEUE_LOCK);
    for path in pending_files(local_dir) {
        let _ = std::fs::remove_file(path);
    }
}

// ---------------------------------------------------------------- queue

#[derive(Clone, Copy)]
#[allow(dead_code)]
enum Job {
    Deliver,
    Flush,
    Barrier,
}

struct Task {
    job: Job,
    path: Option<PathBuf>,
    done: Option<Sender<()>>,
}

static WORKER: Mutex<Option<Sender<Task>>> = Mutex::new(None);

fn worker_sender() -> Option<Sender<Task>> {
    let mut worker = lock(&WORKER);
    if worker.is_none() {
        let (tx, rx) = std::sync::mpsc::channel::<Task>();
        let spawned = std::thread::Builder::new()
            .name("heffy-crash-reports".into())
            .spawn(move || {
                for task in rx {
                    match task.job {
                        Job::Deliver => {
                            if let Some(path) = task.path.as_deref() {
                                deliver_file(path);
                            }
                        }
                        Job::Flush => {
                            if let Some(dir) = task.path.as_deref() {
                                flush_dir(dir);
                            }
                        }
                        Job::Barrier => {}
                    }
                    if let Some(done) = task.done {
                        let _ = done.send(());
                    }
                }
            });
        if spawned.is_ok() {
            *worker = Some(tx);
        }
    }
    worker.clone()
}

/// The single queue owner: every send and every queue pass runs on this
/// one thread in submission order, so a report has only one sender.
fn submit(job: Job, path: Option<PathBuf>, wait: bool) {
    let (done, rx) = if wait {
        let (tx, rx) = std::sync::mpsc::channel();
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };
    let task = Task {
        job,
        path: path.clone(),
        done,
    };
    if let Some(tx) = worker_sender() {
        if tx.send(task).is_ok() {
            if let Some(rx) = rx {
                let _ = rx.recv_timeout(std::time::Duration::from_secs(20));
            }
            return;
        }
    }
    // Worker could not start: do the one job here, same rules.
    match job {
        Job::Deliver => {
            if let Some(path) = path.as_deref() {
                deliver_file(path);
            }
        }
        Job::Flush => {
            if let Some(dir) = path.as_deref() {
                flush_dir(dir);
            }
        }
        Job::Barrier => {}
    }
}

// ---------------------------------------------------------------- sending

/// True when the Worker stored the report or already had that report id
/// (429). Any other status or error is a failed try.
fn delivered(status: Result<u16, String>) -> bool {
    matches!(status, Ok(200..=299) | Ok(429))
}

fn flush_dir(local_dir: &Path) {
    if !current_state().allowed() {
        clear_pending(local_dir);
        return;
    }
    for path in pending_files(local_dir) {
        deliver_file(&path);
    }
}

/// Sends one queued report if the switch is still on and the queued file
/// matches the exact schema. The attempt count is written to disk before the
/// POST; nothing after the POST writes the queue file, so a revoke that
/// deleted it can never be undone by a failing or late worker. A failed or
/// aborted send never removes or drops the queued report: the queue is
/// cleared only by revocation itself (or at the next start for a bad or
/// exhausted file before any send). One claim per report id per session
/// means the startup flush and a crash job never both POST the same report.
fn deliver_file(path: &Path) -> bool {
    let state = current_state();
    let body: String;
    {
        let _q = lock(&QUEUE_LOCK);
        if !state.allowed() {
            return false;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            let _ = std::fs::remove_file(path);
            return false;
        };
        let Ok(mut pending) = serde_json::from_str::<Pending>(&text) else {
            let _ = std::fs::remove_file(path);
            return false;
        };
        if !valid_report(&pending.report) || pending.attempts >= MAX_ATTEMPTS {
            let _ = std::fs::remove_file(path);
            return false;
        }
        {
            let mut claimed = lock(&state.claimed);
            if claimed.iter().any(|id| id == &pending.report.report_id) {
                // Another job already owns this report id in this session:
                // leave the waiting file for the next start.
                return false;
            }
            claimed.push(pending.report.report_id.clone());
        }
        let Ok(serialized) = serde_json::to_string(&pending.report) else {
            let _ = std::fs::remove_file(path);
            return false;
        };
        if serialized.len() > MAX_BODY_BYTES {
            let _ = std::fs::remove_file(path);
            return false;
        }
        pending.attempts = pending.attempts.saturating_add(1);
        // Persist the attempt BEFORE the request: a fatal exit during the
        // POST leaves this count on disk for the next start.
        if write_json_atomic(path, &pending).is_err() {
            let _ = std::fs::remove_file(path);
            return false;
        }
        body = serialized;
    }
    // The worker hands one cancellation token to the transport. The
    // transport opens its request handle, REGISTERS the attempt/handle in the
    // shared slot, THEN reads the consent AtomicBool: false -> it closes the
    // handle and stops; true -> it sends. Revocation stores consent=false
    // (SeqCst) first, then takes the shared slot and closes any registered
    // handle without waiting for the worker. So either the worker sees false,
    // or revocation sees its handle and aborts the send in progress.
    let cancel = Arc::new(Cancel::new(state.clone()));
    let transport = current_transport();
    let status = transport(&body, &cancel);
    let ok = !cancel.is_cancelled() && state.allowed() && delivered(status);
    // Drop this attempt from the shared slot if revocation did not take it.
    cancel.unregister();
    if ok {
        // A confirmed 2xx (or 429) is the only send outcome that clears the file.
        let _q = lock(&QUEUE_LOCK);
        let _ = std::fs::remove_file(path);
        return true;
    }
    false
}

/// Sends the JSON body to the one allowlisted crash endpoint over HTTPS.
fn send_https(body: &str, cancel: &Arc<Cancel>) -> Result<u16, String> {
    let host = crash_host().ok_or("no crash host")?;
    send_endpoint(&host, CRASH_PATH, body, cancel)
}

#[cfg(windows)]
fn send_endpoint(host: &str, path: &str, body: &str, cancel: &Arc<Cancel>) -> Result<u16, String> {
    if !allowed_host(host) || path != CRASH_PATH {
        return Err("not the crash host".into());
    }
    if body.len() > MAX_BODY_BYTES {
        return Err("report too large".into());
    }
    send_request(host, 443, true, path, body, Some(cancel))
}

#[cfg(not(windows))]
fn send_endpoint(host: &str, path: &str, _body: &str, _cancel: &Arc<Cancel>) -> Result<u16, String> {
    if !allowed_host(host) || path != CRASH_PATH {
        return Err("not the crash host".into());
    }
    Err("crash reports are sent on Windows only".into())
}

#[cfg(windows)]
const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
#[cfg(windows)]
const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;
#[cfg(windows)]
const WINHTTP_OPTION_SECURE_PROTOCOLS: u32 = 84;
#[cfg(windows)]
const WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2: u32 = 0x0000_0800;
#[cfg(windows)]
const WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3: u32 = 0x0000_2000;
#[cfg(windows)]
const WINHTTP_ACCESS_TYPE_NO_PROXY: u32 = 1;
#[cfg(windows)]
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
#[cfg(windows)]
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
#[cfg(windows)]
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

#[cfg(windows)]
type WinHandle = *mut std::ffi::c_void;

#[cfg(windows)]
struct WinGuard(Option<WinHandle>);

#[cfg(windows)]
impl WinGuard {
    fn new(handle: WinHandle) -> Self {
        WinGuard(Some(handle))
    }

    fn raw(&self) -> WinHandle {
        self.0.expect("an open WinHTTP handle")
    }

    fn disarm(mut self) -> WinHandle {
        self.0.take().expect("an open WinHTTP handle")
    }
}

#[cfg(windows)]
unsafe fn close_win_handle(handle: WinHandle) {
    #[link(name = "winhttp")]
    unsafe extern "system" {
        fn WinHttpCloseHandle(handle: WinHandle) -> i32;
    }
    // SAFETY: the caller owns a live handle and does not use it afterwards.
    unsafe {
        WinHttpCloseHandle(handle);
    }
}

#[cfg(windows)]
impl Drop for WinGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            // SAFETY: only a live handle from WinHttpOpen/Connect/OpenRequest is stored.
            unsafe {
                close_win_handle(handle);
            }
        }
    }
}

/// Closes the request handle attached to a cancelled-or-finished attempt
/// unless revocation already closed it (closing it aborts a POST in flight).
#[cfg(windows)]
struct CancelCleanup<'a>(&'a Arc<Cancel>);

#[cfg(windows)]
impl Drop for CancelCleanup<'_> {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take_handle() {
            // SAFETY: the handle was attached to this cancel and not closed yet.
            unsafe {
                close_win_handle(handle);
            }
        }
        self.0.unregister();
    }
}

#[cfg(windows)]
fn require_option(result: i32) -> Result<(), String> {
    if result == 0 {
        Err("the connection policy could not be set".into())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
unsafe fn apply_transport_policy(session: WinHandle) -> Result<(), String> {
    #[link(name = "winhttp")]
    unsafe extern "system" {
        fn WinHttpSetOption(handle: WinHandle, option: u32, buffer: *const std::ffi::c_void, length: u32) -> i32;
    }
    // No redirects: the single-host allowlist covers the request itself only.
    let redirect: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    let set_redirect = unsafe {
        WinHttpSetOption(
            session,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirect as *const u32).cast::<std::ffi::c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    require_option(set_redirect)?;
    // TLS 1.2 and 1.3 only, as strict as the other provider connections.
    let protocols: u32 = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
    let set_tls = unsafe {
        WinHttpSetOption(
            session,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            (&protocols as *const u32).cast::<std::ffi::c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    require_option(set_tls)
}

/// One WinHTTP POST to `host:port`. Production reaches it only through
/// `send_endpoint` with the allowlisted host, HTTPS and a [`Cancel`] token;
/// tests also use it with `cancel = None` for a local plain-HTTP server to
/// check the redirect policy on Windows.
#[cfg(windows)]
fn send_request(
    host: &str,
    port: u16,
    secure: bool,
    path: &str,
    body: &str,
    cancel: Option<&Arc<Cancel>>,
) -> Result<u16, String> {
    use std::ffi::c_void;

    #[link(name = "winhttp")]
    unsafe extern "system" {
        fn WinHttpOpen(
            agent: *const u16,
            access_type: u32,
            proxy: *const u16,
            proxy_bypass: *const u16,
            flags: u32,
        ) -> WinHandle;
        fn WinHttpConnect(session: WinHandle, server: *const u16, port: u16, reserved: u32) -> WinHandle;
        fn WinHttpOpenRequest(
            connect: WinHandle,
            verb: *const u16,
            object: *const u16,
            version: *const u16,
            referrer: *const u16,
            accept_types: *const *const u16,
            flags: u32,
        ) -> WinHandle;
        fn WinHttpSendRequest(
            request: WinHandle,
            headers: *const u16,
            headers_length: u32,
            optional: *const c_void,
            optional_length: u32,
            total_length: u32,
            context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(request: WinHandle, reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            request: WinHandle,
            info_level: u32,
            name: *const u16,
            buffer: *mut c_void,
            buffer_length: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpSetTimeouts(session: WinHandle, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let agent = wide("Heffy-crash-report/1.0");
    // SAFETY: all pointers are valid wide strings or null as the API allows;
    // each handle is closed by Guard when it leaves scope.
    let session = unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if session.is_null() {
        return Err("no HTTP session".into());
    }
    let session = WinGuard::new(session);
    unsafe {
        WinHttpSetTimeouts(session.raw(), 4_000, 4_000, 4_000, 4_000);
        apply_transport_policy(session.raw())?;
    }
    let host_w = wide(host);
    let connect = unsafe { WinHttpConnect(session.raw(), host_w.as_ptr(), port, 0) };
    if connect.is_null() {
        return Err("no connection".into());
    }
    let connect = WinGuard::new(connect);
    let verb = wide("POST");
    let object = wide(path);
    let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
    let request = unsafe {
        WinHttpOpenRequest(
            connect.raw(),
            verb.as_ptr(),
            object.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        )
    };
    if request.is_null() {
        return Err("no request".into());
    }
    let request = WinGuard::new(request);
    let handle = request.raw();
    // Worker order: the request handle is opened above, REGISTERED in the
    // shared slot here, and only THEN is the consent AtomicBool read. A
    // revocation after this registration takes the slot and closes this
    // handle from its own thread, aborting a send in progress.
    let _cancel_owner = if let Some(cancel) = cancel {
        if !cancel.register_handle(handle) {
            return Err("request cancelled".into());
        }
        let _ = request.disarm();
        Some(CancelCleanup(cancel))
    } else {
        None
    };
    if let Some(cancel) = cancel {
        // Read the consent switch (SeqCst) after registering the handle.
        // False means revocation already started: close and stop, no send.
        if !cancel.consent_on() || cancel.is_cancelled() {
            return Err("consent withdrawn".into());
        }
    }
    let headers = wide("Content-Type: application/json\r\n");
    let sent = unsafe {
        WinHttpSendRequest(
            handle,
            headers.as_ptr(),
            u32::MAX,
            body.as_ptr().cast::<c_void>(),
            body.len() as u32,
            body.len() as u32,
            0,
        )
    };
    if sent == 0 {
        return Err("send failed".into());
    }
    let received = unsafe { WinHttpReceiveResponse(handle, std::ptr::null_mut()) };
    if received == 0 {
        return Err("no response".into());
    }
    let mut status: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let queried = unsafe {
        WinHttpQueryHeaders(
            handle,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status as *mut u32).cast::<c_void>(),
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if queried == 0 {
        return Err("no status".into());
    }
    Ok(status as u16)
}

// --------------------------------------------------------------- randomness

fn new_report_id() -> String {
    let mut b = [0u8; 16];
    if !fill_random(&mut b) {
        // Never expected on Windows; still a valid, unique-enough UUIDv4.
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0u128, |d| d.as_nanos());
        let mix = t ^ ((std::process::id() as u128) << 64) ^ 0x9E37_79B9_7F4A_7C15u128;
        b = mix.to_le_bytes();
    }
    b[6] = (b[6] & 0x0f) | 0x40; // version 4
    b[8] = (b[8] & 0x3f) | 0x80; // RFC 4122 variant
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

#[cfg(windows)]
fn fill_random(buf: &mut [u8]) -> bool {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(alg: *mut std::ffi::c_void, buf: *mut u8, len: u32, flags: u32) -> i32;
    }
    // BCRYPT_USE_SYSTEM_PREFERRED_RNG = 2
    unsafe { BCryptGenRandom(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, 2) == 0 }
}

#[cfg(not(windows))]
fn fill_random(buf: &mut [u8]) -> bool {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(buf))
        .is_ok()
}

#[cfg(windows)]
fn os_build() -> String {
    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform_id: u32,
        csd: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }
    let mut info = OsVersionInfoW {
        size: std::mem::size_of::<OsVersionInfoW>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform_id: 0,
        csd: [0; 128],
    };
    // SAFETY: RtlGetVersion fills the fixed-size struct whose size is set.
    let status = unsafe { RtlGetVersion(&mut info) };
    if status == 0 && info.build > 0 {
        format!("{}.{} build {}", info.major, info.minor, info.build)
    } else {
        "Windows".into()
    }
}

#[cfg(not(windows))]
fn os_build() -> String {
    "Windows".into()
}

// --------------------------------------------------------------- redaction

/// Scrubs `text` of configured key values, URL credentials, passwords,
/// key-shaped tokens, random-looking secrets and user names in file paths.
pub fn redact(text: &str) -> String {
    redact_with(text, &[])
}

fn env_secrets() -> Vec<String> {
    let mut out = Vec::new();
    for (name, value) in std::env::vars() {
        let upper = name.to_ascii_uppercase();
        if value.len() >= 8
            && (upper.ends_with("_API_KEY")
                || upper.ends_with("_KEY")
                || upper.ends_with("_TOKEN")
                || upper.ends_with("_SECRET"))
        {
            out.push(value);
        }
    }
    out
}

fn env_profile() -> Option<String> {
    for name in ["USERPROFILE", "HOME"] {
        if let Some(v) = std::env::var_os(name) {
            let s = v.to_string_lossy().trim_end_matches(['\\', '/']).to_string();
            if s.len() > 3 {
                return Some(s);
            }
        }
    }
    None
}

fn redact_with(text: &str, extra: &[String]) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut secrets: Vec<String> = env_secrets();
    secrets.extend(extra.iter().filter(|v| v.len() >= 8).cloned());
    if let Some(home) = env_profile() {
        secrets.push(home);
    }
    secrets.sort_by_key(|a| std::cmp::Reverse(a.len()));
    secrets.dedup();
    let mut out = text.to_string();
    for secret in &secrets {
        if out.contains(secret.as_str()) {
            out = out.replace(secret.as_str(), MARK);
        }
    }
    out = scrub_user_paths(&out);
    out = scrub_url_credentials(&out);
    out = replace_authorization(&out);
    out = replace_bearer_basic(&out);
    for (prefix, min) in [
        ("sk-", 8usize),
        ("xoxb-", 8),
        ("xoxp-", 8),
        ("xoxa-", 8),
        ("xoxr-", 8),
        ("xoxs-", 8),
        ("vck_", 16),
        ("gsk_", 16),
        ("AIza", 30),
        ("ghp_", 20),
        ("gho_", 20),
        ("github_pat_", 20),
    ] {
        out = replace_prefixed(&out, prefix, min, false);
    }
    out = replace_prefixed(&out, "eyJ", 20, true);
    for name in [
        "x-api-key",
        "x-goog-api-key",
        "api_key",
        "apikey",
        "api-key",
        "access_token",
        "access-token",
        "x-amz-signature",
        "sharedaccesssignature",
        "sharedaccesskey",
        "accountkey",
        "signature",
        "secret",
        "password",
        "passwd",
        "passcode",
        "pwd",
        "sig",
        "token",
    ] {
        out = scrub_assignment(&out, name, false);
    }
    out = scrub_assignment(&out, "key", true);
    out = scrub_long_runs(&out);
    out
}

fn find_ci(lower: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= lower.len() || lower.len() - from < needle.len() {
        return None;
    }
    lower[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// `C:\Users\<name>`, `C:/Users/<name>`, `/home/<name>`: the account name
/// becomes `[user]`, so no path carries the person's name. Scans and slices
/// on UTF-8 character boundaries, even for very long non-ASCII names.
fn scrub_user_paths(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = &lb[i..];
        let (plen, ok) = if rest.starts_with(b"users\\") || rest.starts_with(b"users/") {
            (6usize, i == 0 || matches!(lb[i - 1], b':' | b'\\' | b'/'))
        } else if rest.starts_with(b"home\\") || rest.starts_with(b"home/") {
            (5usize, i > 0 && matches!(lb[i - 1], b'/' | b'\\'))
        } else {
            (0, false)
        };
        if plen == 0 || !ok {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        let start = i + plen;
        let mut end = start;
        while end < bytes.len() {
            let b = bytes[end];
            if matches!(
                b,
                b'\\' | b'/' | b'"' | b'\'' | b'<' | b'>' | b'\n' | b'\r' | b'\t' | b',' | b';' | b')' | b']' | b'}'
            ) {
                break;
            }
            end += text[end..].chars().next().map_or(1, char::len_utf8);
        }
        if end > start {
            out.push_str(&text[cursor..start]);
            out.push_str(USER);
            cursor = end;
            i = end;
        } else {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// `scheme://user:password@host`: the credentials become `[redacted]`.
fn scrub_url_credentials(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut search = 0usize;
    while let Some(rel) = text[search..].find("://") {
        let scheme_end = search + rel;
        let host_start = scheme_end + 3;
        let mut end = host_start;
        while end < bytes.len()
            && !bytes[end].is_ascii_whitespace()
            && !matches!(
                bytes[end],
                b'"' | b'\'' | b'<' | b'>' | b')' | b'(' | b']' | b'[' | b',' | b';'
            )
        {
            end += 1;
        }
        if let Some(at_rel) = text[host_start..end].rfind('@') {
            let at = host_start + at_rel;
            if at > host_start {
                out.push_str(&text[cursor..host_start]);
                out.push_str(MARK);
                cursor = at;
            }
        }
        search = end.max(host_start);
    }
    out.push_str(&text[cursor..]);
    out
}

/// `Authorization: Bearer abc...`, `Authorization: <raw token>`.
fn replace_authorization(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut pos = 0usize;
    while let Some(at) = find_ci(lb, b"authorization", pos) {
        let after = at + "authorization".len();
        if after < bytes.len() && (bytes[after].is_ascii_alphanumeric() || bytes[after] == b'_') {
            pos = after;
            continue;
        }
        let mut j = after;
        if j < bytes.len() && matches!(bytes[j], b'"' | b'\'') {
            j += 1;
        }
        while j < bytes.len() && bytes[j] == b' ' {
            j += 1;
        }
        if j >= bytes.len() || !matches!(bytes[j], b':' | b'=') {
            pos = after;
            continue;
        }
        j += 1;
        while j < bytes.len() && (bytes[j] == b' ' || matches!(bytes[j], b'"' | b'\'')) {
            j += 1;
        }
        let mut val_start = j;
        // Keep a known scheme word ("Bearer", "Basic", ...) and scrub the token after it.
        let remaining = &lb[j..];
        for scheme in [
            b"bearer".as_slice(),
            b"basic",
            b"token",
            b"apikey",
            b"api-key",
            b"oauth",
            b"digest",
        ] {
            if remaining.starts_with(scheme) && j + scheme.len() < bytes.len() && bytes[j + scheme.len()] == b' ' {
                let mut k = j + scheme.len();
                while k < bytes.len() && bytes[k] == b' ' {
                    k += 1;
                }
                val_start = k;
                break;
            }
        }
        let mut end = val_start;
        while end < bytes.len()
            && !bytes[end].is_ascii_whitespace()
            && !matches!(
                bytes[end],
                b'"' | b'\'' | b',' | b';' | b'<' | b'>' | b'&' | b'}' | b')'
            )
        {
            end += 1;
        }
        if end > val_start && end - val_start >= 4 {
            out.push_str(&text[cursor..val_start]);
            out.push_str(MARK);
            cursor = end;
            pos = end;
        } else {
            pos = after;
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// `Bearer <token>` and `Basic <token>` anywhere, keeping the scheme word.
fn replace_bearer_basic(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut pos = 0usize;
    while pos < bytes.len() {
        let hit = ["bearer ", "basic "]
            .iter()
            .filter_map(|p| find_ci(lb, p.as_bytes(), pos))
            .min();
        let Some(at) = hit else { break };
        let word_ok = at == 0 || !(lb[at - 1].is_ascii_alphanumeric() || lb[at - 1] == b'_');
        let scheme_len = if lb[at..].starts_with(b"bearer ") { 7 } else { 6 };
        let mut k = at + scheme_len;
        while k < bytes.len() && bytes[k] == b' ' {
            k += 1;
        }
        let start = k;
        while k < bytes.len()
            && (bytes[k].is_ascii_alphanumeric() || matches!(bytes[k], b'.' | b'_' | b'~' | b'+' | b'/' | b'=' | b'-'))
        {
            k += 1;
        }
        if word_ok && k - start >= 6 {
            out.push_str(&text[cursor..start]);
            out.push_str(MARK);
            cursor = k;
            pos = k;
        } else {
            pos = at + scheme_len;
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// A token with a known key prefix (`sk-`, `xoxb-`, ...): scrubbed whole.
fn replace_prefixed(text: &str, prefix: &str, min_tail: usize, dots: bool) -> String {
    let lower = text.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let bytes = text.as_bytes();
    let needle = prefix.to_ascii_lowercase();
    let nb = needle.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut pos = 0usize;
    while let Some(at) = find_ci(lb, nb, pos) {
        let boundary = at == 0 || !(lb[at - 1].is_ascii_alphanumeric() || lb[at - 1] == b'_');
        let mut end = at + nb.len();
        while end < bytes.len()
            && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b'-') || (dots && bytes[end] == b'.'))
        {
            end += 1;
        }
        if boundary && end - (at + nb.len()) >= min_tail {
            out.push_str(&text[cursor..at]);
            out.push_str(MARK);
            cursor = end;
            pos = end;
        } else {
            pos = at + nb.len();
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// `password=...`, `token: ...`, `api_key=...`, `?key=...`.
fn scrub_assignment(text: &str, name: &str, query_only: bool) -> String {
    let lower = text.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let bytes = text.as_bytes();
    let needle = name.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut pos = 0usize;
    while let Some(at) = find_ci(lb, needle, pos) {
        let prev_ok = if query_only {
            at > 0 && matches!(lb[at - 1], b'?' | b'&' | b';')
        } else {
            at == 0 || !(lb[at - 1].is_ascii_alphanumeric() || lb[at - 1] == b'_')
        };
        let mut j = at + needle.len();
        if j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
            pos = j;
            continue;
        }
        if !prev_ok {
            pos = j;
            continue;
        }
        if j < bytes.len() && matches!(bytes[j], b'"' | b'\'') {
            j += 1;
        }
        while j < bytes.len() && bytes[j] == b' ' {
            j += 1;
        }
        if j >= bytes.len() || !matches!(bytes[j], b':' | b'=') {
            pos = at + needle.len();
            continue;
        }
        j += 1;
        while j < bytes.len() && (bytes[j] == b' ' || matches!(bytes[j], b'"' | b'\'')) {
            j += 1;
        }
        let start = j;
        let mut end = start;
        while end < bytes.len()
            && !bytes[end].is_ascii_whitespace()
            && !matches!(
                bytes[end],
                b'"' | b'\'' | b'&' | b',' | b';' | b'}' | b'<' | b'>' | b')' | b']'
            )
        {
            end += 1;
        }
        if end > start && end - start >= 4 {
            out.push_str(&text[cursor..start]);
            out.push_str(MARK);
            cursor = end;
            pos = end;
        } else {
            pos = at + needle.len();
        }
    }
    out.push_str(&text[cursor..]);
    out
}

fn looks_random(piece: &str) -> bool {
    if piece.len() < 16 {
        return false;
    }
    let digits = piece.bytes().filter(|b| b.is_ascii_digit()).count();
    let letters = piece.bytes().filter(|b| b.is_ascii_alphabetic()).count();
    if digits < 2 || letters < 2 {
        return false;
    }
    let mut seen = [false; 128];
    let mut distinct = 0usize;
    for b in piece.bytes() {
        let i = (b as usize) & 0x7f;
        if b.is_ascii_alphanumeric() && !seen[i] {
            seen[i] = true;
            distinct += 1;
        }
    }
    distinct >= 10
}

/// Long random-looking runs (a key with no known shape) and `****`-masked
/// keys are scrubbed; ordinary words, symbols and paths stay readable.
fn scrub_long_runs(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut i = 0usize;
    let is_run = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'*' | b'+' | b'/' | b'=' | b'-');
    while i < bytes.len() {
        if !is_run(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && is_run(bytes[i]) {
            i += 1;
        }
        let run = &text[start..i];
        if run.len() >= 16 && !run.contains("://") {
            let masked = run.contains("****") && run.bytes().any(|b| b.is_ascii_alphanumeric());
            let random = run.split(['-', '_', '*', '+', '/', '=']).any(looks_random);
            if masked || random {
                out.push_str(&text[cursor..start]);
                out.push_str(MARK);
                cursor = i;
            }
        }
    }
    out.push_str(&text[cursor..]);
    out
}

// -------------------------------------------------------------------- tests

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use std::sync::MutexGuard;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    pub(crate) struct RuntimeGuard {
        _lock: MutexGuard<'static, ()>,
    }

    impl Drop for RuntimeGuard {
        fn drop(&mut self) {
            wait_idle();
            *lock(&RUNTIME_OVERRIDE) = None;
        }
    }

    static OPTIN_DELETE_FAILS: AtomicBool = AtomicBool::new(false);

    pub(crate) fn optin_delete_fails() -> bool {
        OPTIN_DELETE_FAILS.load(Ordering::SeqCst)
    }

    /// Test hook: make deleting the opt-in file fail so the overwrite-with-off
    /// fallback runs. Only tests holding the runtime lock touch it.
    pub(crate) fn fail_optin_delete(on: bool) {
        OPTIN_DELETE_FAILS.store(on, Ordering::SeqCst);
    }

    pub(crate) fn install(
        transport: impl Fn(&str, &Arc<Cancel>) -> Result<u16, String> + Send + Sync + 'static,
        opted_in: bool,
        keep_on_pc: bool,
    ) -> RuntimeGuard {
        let test_lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        wait_idle();
        *lock(&RUNTIME_OVERRIDE) = Some(Runtime {
            transport: Arc::new(transport),
            state: Arc::new(SwitchState::new(opted_in, keep_on_pc)),
            owner: std::thread::current().id(),
        });
        RuntimeGuard { _lock: test_lock }
    }

    /// The session switch as the sender sees it (for controller tests).
    pub(crate) fn allowed() -> bool {
        current_state().allowed()
    }

    /// Runs the queued crash job for one pending file on the one worker.
    pub(crate) fn deliver(path: &Path) {
        submit(Job::Deliver, Some(path.to_path_buf()), true);
    }

    pub(crate) fn wait_idle() {
        submit(Job::Barrier, None, true);
    }
}

#[cfg(test)]
mod tests {
    use super::test_support;
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    fn dir(tag: &str) -> PathBuf {
        crate::settings::temp_dir(tag)
    }

    fn frames(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn sample_frames() -> Vec<String> {
        frames(&["heffy_app::crash_report::tests::on_sends+0x1a", "heffy_app::main+0x42"])
    }

    fn body_keys(body: &str) -> Vec<String> {
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        let mut keys: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    }

    fn data_dir(dir: &Path) -> PathBuf {
        dir.join("data")
    }

    /// The unsealed record a successful opt-in leaves in the data dir.
    fn record_optin(data: &Path) {
        std::fs::create_dir_all(data).unwrap();
        std::fs::write(optin_file(data), OPTIN_ON).unwrap();
    }

    /// A local fake of the crash Worker on 127.0.0.1: reads one HTTP request
    /// and answers with `status`. Returns the request body and the listener.
    fn fake_server(
        status: u16,
    ) -> (
        SocketAddr,
        std::sync::mpsc::Receiver<(String, String)>,
        std::thread::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut buf = Vec::new();
                let mut tmp = [0u8; 1024];
                let mut header_end = None;
                let mut length = 0usize;
                loop {
                    let n = match stream.read(&mut tmp) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none()
                        && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
                        for line in head.lines() {
                            if let Some(v) = line.strip_prefix("content-length:") {
                                length = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && buf.len() >= end + length
                    {
                        break;
                    }
                }
                let head = String::from_utf8_lossy(&buf).to_string();
                let body = header_end.map_or(String::new(), |end| String::from_utf8_lossy(&buf[end..]).to_string());
                let _ = tx.send((head, body));
                let reply = format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (addr, rx, handle)
    }

    /// Plain-HTTP loopback POST used as the injected transport in tests.
    fn loopback_post(addr: SocketAddr, body: &str) -> Result<u16, String> {
        let mut stream = TcpStream::connect(addr).map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .map_err(|e| e.to_string())?;
        let req = format!(
            "POST /v1/crash HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let mut resp = String::new();
        stream.read_to_string(&mut resp).map_err(|e| e.to_string())?;
        let status = resp
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or("no status line")?;
        Ok(status)
    }

    fn transport_to(addr: SocketAddr) -> impl Fn(&str, &Arc<Cancel>) -> Result<u16, String> + Send + Sync + 'static {
        move |body: &str, _cancel: &Arc<Cancel>| loopback_post(addr, body)
    }

    #[test]
    fn off_by_default_writes_only_a_local_report_and_never_touches_the_fake_server() {
        assert!(
            !crate::contracts::Settings::default().crash_reports,
            "the setting default is off"
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let dir = dir("crash-off");
        let data = data_dir(&dir);
        let _rt = test_support::install(transport_to(addr), false, false);
        record_crash_at(&dir, "rust_panic", &sample_frames());
        assert!(pending_files(&dir).is_empty(), "nothing waits to be sent");
        let local = std::fs::read_to_string(reports_dir(&dir).join(LOCAL_REPORT)).unwrap();
        assert!(local.contains("heffy_app::crash_report"), "{local}");
        // A pending file left from an earlier session is cleared when off.
        let stale = build_report("rust_panic", &sample_frames());
        let path = write_pending(&dir, &stale, 0).unwrap();
        start(&dir, &data, false);
        assert!(
            !path.exists() && pending_files(&dir).is_empty(),
            "off clears waiting reports"
        );
        std::thread::sleep(Duration::from_millis(50));
        assert!(listener.accept().is_err(), "the fake server saw no connection");
    }

    #[test]
    fn on_sends_exactly_one_request_with_only_the_six_allowed_fields() {
        let (addr, rx, server) = fake_server(202);
        let dir = dir("crash-on");
        let data = data_dir(&dir);
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let _rt = test_support::install(
            move |body: &str, _cancel: &Arc<Cancel>| {
                c.fetch_add(1, Ordering::SeqCst);
                loopback_post(addr, body)
            },
            true,
            false,
        );
        record_crash_at(&dir, "rust_panic", &sample_frames());
        let (_head, body) = rx.recv_timeout(Duration::from_secs(5)).expect("one request");
        assert_eq!(
            body_keys(&body),
            ["app_version", "arch", "error_code", "os_build", "report_id", "stack"],
            "exactly the six fields the Worker accepts"
        );
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["app_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(v["error_code"], "rust_panic");
        assert!(is_uuid_v4(v["report_id"].as_str().unwrap()), "{}", v["report_id"]);
        assert_eq!(
            v["stack"].as_str().unwrap(),
            "heffy_app::crash_report::tests::on_sends+0x1a\nheffy_app::main+0x42",
            "only frames are uploaded"
        );
        assert!(pending_files(&dir).is_empty(), "the delivered report is gone");
        // A start pass sends nothing again: exactly one request in all.
        record_optin(&data);
        start(&dir, &data, true);
        test_support::wait_idle();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "exactly one request in all");
        let _ = server.join();
    }

    #[test]
    fn the_first_attempt_survives_a_fatal_exit_and_attempts_persist_before_sending() {
        if let Ok(dir) = std::env::var("HEFFY_CRASH_FATAL_CHILD") {
            let dir = PathBuf::from(dir);
            let _rt = test_support::install(
                |_body: &str, _cancel: &Arc<Cancel>| {
                    // Fatal exit while the POST is "in flight".
                    std::process::exit(17);
                },
                true,
                false,
            );
            record_crash_at(&dir, "rust_panic", &sample_frames());
            std::process::exit(0);
        }
        let dir = dir("crash-fatal-child");
        let exe = std::env::current_exe().unwrap();
        let status = std::process::Command::new(exe)
            .args([
                "--exact",
                "crash_report::tests::the_first_attempt_survives_a_fatal_exit_and_attempts_persist_before_sending",
                "--nocapture",
            ])
            .env("HEFFY_CRASH_FATAL_CHILD", &dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(17), "the child exited during the POST");
        let files = pending_files(&dir);
        assert_eq!(files.len(), 1, "the pending report is still on disk");
        let pending: Pending = serde_json::from_str(&std::fs::read_to_string(&files[0]).unwrap()).unwrap();
        assert_eq!(pending.attempts, 1, "the attempt was persisted before the POST");
        assert!(valid_report(&pending.report));
    }

    #[test]
    fn a_failed_send_is_silent_retried_at_next_start_and_dropped_after_three_tries() {
        let dir = dir("crash-retry");
        let data = data_dir(&dir);
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let _rt = test_support::install(
            move |_body: &str, _cancel: &Arc<Cancel>| {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(503)
            },
            true,
            false,
        );
        record_crash_at(&dir, "brain_exit_1", &sample_frames());
        assert_eq!(
            (calls.load(Ordering::SeqCst), pending_files(&dir).len()),
            (1, 1),
            "first try failed, report waits"
        );
        let attempts_on_disk = |dir: &Path| -> u32 {
            let p = &pending_files(dir)[0];
            serde_json::from_str::<Pending>(&std::fs::read_to_string(p).unwrap())
                .unwrap()
                .attempts
        };
        assert_eq!(attempts_on_disk(&dir), 1, "attempt persisted");
        record_optin(&data);
        start(&dir, &data, true);
        test_support::wait_idle();
        assert_eq!(
            (calls.load(Ordering::SeqCst), pending_files(&dir).len()),
            (2, 1),
            "second try failed, still waits"
        );
        assert_eq!(attempts_on_disk(&dir), 2);
        start(&dir, &data, true);
        test_support::wait_idle();
        assert_eq!(
            (calls.load(Ordering::SeqCst), pending_files(&dir).len()),
            (3, 1),
            "third try failed, report stays; a failed send never drops the queue"
        );
        assert_eq!(attempts_on_disk(&dir), 3);
        start(&dir, &data, true);
        test_support::wait_idle();
        assert_eq!(calls.load(Ordering::SeqCst), 3, "at most three tries in all");
        assert!(
            pending_files(&dir).is_empty(),
            "the next start drops the exhausted report without another attempt"
        );

        // Revoking clears a waiting report and sends nothing more; the
        // revocation marker stays in the data dir for the next start.
        record_crash_at(&dir, "brain_exit_1", &sample_frames());
        assert_eq!(pending_files(&dir).len(), 1);
        let before = calls.load(Ordering::SeqCst);
        revoke(&dir, &data);
        test_support::wait_idle();
        assert!(pending_files(&dir).is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), before, "no request when off");
        assert!(revocation_marked(&data), "revocation is durable");
        assert!(!test_support::allowed());
    }

    #[test]
    fn one_queue_owner_sends_a_queued_report_once_even_with_two_start_passes() {
        let dir = dir("crash-one-owner");
        let data = data_dir(&dir);
        let report = build_report("rust_panic", &sample_frames());
        let path = write_pending(&dir, &report, 0).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let _rt = test_support::install(
            move |body: &str, _cancel: &Arc<Cancel>| {
                c.fetch_add(1, Ordering::SeqCst);
                let v: serde_json::Value = serde_json::from_str(body).unwrap();
                assert_eq!(v["report_id"], report_id_of(&report));
                Ok(202)
            },
            true,
            false,
        );
        record_optin(&data);
        start(&dir, &data, true);
        start(&dir, &data, true);
        test_support::wait_idle();
        assert!(!path.exists(), "delivered once and removed");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "the single queue owner sent it once");
    }

    #[test]
    fn a_failed_startup_flush_is_not_reposted_by_the_crash_job_in_the_same_session() {
        let dir = dir("crash-one-claim");
        let data = data_dir(&dir);
        let blocker = build_report("rust_panic", &sample_frames());
        let blocker_path = write_pending(&dir, &blocker, 0).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let gate = Arc::new((Mutex::new((false, false)), std::sync::Condvar::new()));
        let g = gate.clone();
        let _rt = test_support::install(
            move |_body: &str, _cancel: &Arc<Cancel>| {
                // Hold the one worker busy while the startup flush and the
                // crash job queue up behind an earlier failed send.
                if c.fetch_add(1, Ordering::SeqCst) == 0 {
                    let mut state = g.0.lock().unwrap();
                    state.0 = true;
                    g.1.notify_all();
                    while !state.1 {
                        state = g.1.wait(state).unwrap();
                    }
                }
                Ok(503)
            },
            true,
            false,
        );
        // One earlier job holds the worker inside its failed POST.
        let bp = blocker_path.clone();
        let holder = std::thread::spawn(move || test_support::deliver(&bp));
        {
            let mut entered = gate.0.lock().unwrap();
            while !entered.0 {
                entered = gate.1.wait(entered).unwrap();
            }
        }
        // The startup flush is queued first, then a crash writes its report
        // and queues its crash job. The worker reaches the flush first.
        record_optin(&data);
        start(&dir, &data, true);
        let dir2 = dir.clone();
        let crash_job = std::thread::spawn(move || record_crash_at(&dir2, "rust_panic", &sample_frames()));
        let crash_path = loop {
            let files = pending_files(&dir);
            if files.len() >= 2 {
                break files.into_iter().find(|p| p != &blocker_path).unwrap();
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        // Let the worker finish its blocked send: the flush picks up the new
        // report and its send fails; then the queued crash job runs.
        {
            let mut state = gate.0.lock().unwrap();
            state.1 = true;
            gate.1.notify_all();
        }
        let _ = holder.join();
        crash_job.join().unwrap();
        test_support::wait_idle();
        // The startup flush retries the earlier waiting report once and tries
        // the new report once; the crash job queued for that same report id
        // must not POST it a second time.
        assert_eq!(
            calls.load(Ordering::SeqCst),
            3,
            "one try before start, one retry of the earlier report by the flush, one for the new report; the crash job did not re-POST it"
        );
        let crash_attempts: Pending = serde_json::from_str(&std::fs::read_to_string(&crash_path).unwrap()).unwrap();
        assert_eq!(
            crash_attempts.attempts, 1,
            "the new report is still waiting for the next start"
        );
        assert!(valid_report(&crash_attempts.report));
        let blocker_attempts: Pending = serde_json::from_str(&std::fs::read_to_string(&blocker_path).unwrap()).unwrap();
        assert_eq!(
            blocker_attempts.attempts, 2,
            "the earlier report was retried once by the flush"
        );
    }

    fn report_id_of(r: &CrashReport) -> &str {
        &r.report_id
    }

    #[test]
    fn revoking_during_a_blocked_send_aborts_it_at_once_without_reporting_delivery() {
        let dir = dir("crash-revoke-in-flight");
        let data = data_dir(&dir);
        let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let sends = Arc::new(AtomicUsize::new(0));
        let s = sends.clone();
        let aborted_seen = Arc::new(AtomicBool::new(false));
        let a = aborted_seen.clone();
        let _rt = test_support::install(
            move |_body: &str, cancel: &Arc<Cancel>| {
                // Open attempt -> register in the shared slot -> read consent.
                assert!(cancel.register_in_flight(), "attempt registered");
                if !cancel.consent_on() || cancel.is_cancelled() {
                    return Err("consent withdrawn".into());
                }
                s.fetch_add(1, Ordering::SeqCst);
                entered_tx.send(()).unwrap();
                // Blocked inside the send, like WinHttpSendRequest still
                // running: this transport does not watch the token, so
                // revocation must not wait for it to return.
                release_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .expect("the test releases the blocked send");
                if cancel.is_cancelled() {
                    a.store(true, Ordering::SeqCst);
                    Err("aborted".into())
                } else {
                    Ok(202)
                }
            },
            true,
            false,
        );
        record_optin(&data);
        let report = build_report("rust_panic", &sample_frames());
        let path = write_pending(&dir, &report, 0).unwrap();
        let deliver_path = path.clone();
        let worker = std::thread::spawn(move || deliver_file(&deliver_path));
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the worker reached the send");
        assert_eq!(sends.load(Ordering::SeqCst), 1, "send phase started");
        // Revocation returns at once while the send is still blocked: it only
        // stores consent off, takes the slot and cancels; it never waits for
        // the blocked transport to return.
        let started = std::time::Instant::now();
        let durable = revoke(&dir, &data);
        assert!(durable, "revocation was durable");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "revocation did not wait for the blocked send"
        );
        assert!(
            !test_support::allowed(),
            "consent is off before the blocked send returns"
        );
        assert!(pending_files(&dir).is_empty(), "revocation cleared the waiting queue");
        assert!(revocation_marked(&data), "revocation marker written");
        assert!(!optin_recorded(&data), "opt-in file deleted");
        // Let the blocked transport return: its registered attempt was aborted.
        release_tx.send(()).unwrap();
        let delivered = worker.join().unwrap();
        assert!(!delivered, "the aborted send is not reported as delivered");
        assert!(
            aborted_seen.load(Ordering::SeqCst),
            "revocation aborted the registered attempt"
        );
        assert_eq!(sends.load(Ordering::SeqCst), 1, "only the one attempt in flight");
        assert!(
            pending_files(&dir).is_empty(),
            "the failed worker did not recreate the queue file"
        );
        // A new crash after opt-out writes only the local report.
        record_crash_at(&dir, "rust_panic", &sample_frames());
        assert_eq!(sends.load(Ordering::SeqCst), 1);
        assert!(pending_files(&dir).is_empty());
        assert!(reports_dir(&dir).join(LOCAL_REPORT).exists());
        // A report queued after revocation never starts a send at all; the
        // failed stop does not drop it, and the next off start clears it.
        let late = write_pending(&dir, &build_report("rust_panic", &sample_frames()), 0).unwrap();
        assert!(!deliver_file(&late), "the late report is not sent");
        assert_eq!(sends.load(Ordering::SeqCst), 1, "no send starts while off");
        assert!(late.exists(), "a failed send never drops the queue file");
        start(&dir, &data, false);
        test_support::wait_idle();
        assert!(!late.exists(), "an off start clears waiting reports");
    }

    #[test]
    fn revoking_between_register_and_send_means_the_send_never_starts() {
        let dir = dir("crash-revoke-before-send");
        let data = data_dir(&dir);
        let (registered_tx, registered_rx) = std::sync::mpsc::channel::<()>();
        let (proceed_tx, proceed_rx) = std::sync::mpsc::channel::<()>();
        let proceed_rx = Mutex::new(proceed_rx);
        let sends = Arc::new(AtomicUsize::new(0));
        let s = sends.clone();
        let _rt = test_support::install(
            move |_body: &str, cancel: &Arc<Cancel>| {
                // Open request handle -> REGISTER in the shared slot.
                assert!(cancel.register_in_flight(), "attempt registered");
                registered_tx.send(()).unwrap();
                // Pause between registration and the consent read.
                proceed_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .expect("the test resumed the worker");
                // THEN read consent (SeqCst): false -> close and stop.
                if !cancel.consent_on() || cancel.is_cancelled() {
                    return Err("consent withdrawn".into());
                }
                s.fetch_add(1, Ordering::SeqCst);
                Ok(202)
            },
            true,
            false,
        );
        record_optin(&data);
        let report = build_report("rust_panic", &sample_frames());
        let path = write_pending(&dir, &report, 0).unwrap();
        let deliver_path = path.clone();
        let worker = std::thread::spawn(move || deliver_file(&deliver_path));
        registered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the worker registered its handle");
        // Revoke while the worker is paused between register and send.
        revoke(&dir, &data);
        assert!(!test_support::allowed(), "consent is off");
        proceed_tx.send(()).unwrap();
        let delivered = worker.join().unwrap();
        assert!(!delivered, "nothing reported as delivered");
        assert_eq!(sends.load(Ordering::SeqCst), 0, "the send never started");
        assert!(pending_files(&dir).is_empty(), "revocation cleared the queue");
        assert!(!optin_recorded(&data), "opt-in file deleted");
    }

    #[test]
    fn startup_needs_both_the_protected_yes_and_the_unsealed_opt_in_file() {
        let dir = dir("crash-optin-file");
        let data = data_dir(&dir);
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let _rt = test_support::install(
            move |_body: &str, _cancel: &Arc<Cancel>| {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(202)
            },
            true,
            false,
        );
        // Protected copy says on, but no opt-in file exists: stays off.
        start(&dir, &data, true);
        test_support::wait_idle();
        assert!(!test_support::allowed(), "sealed on alone does not arm");
        assert!(pending_files(&dir).is_empty());
        // Opt-in file exists, but the protected copy says off: stays off.
        record_optin(&data);
        start(&dir, &data, false);
        test_support::wait_idle();
        assert!(!test_support::allowed(), "the opt-in file alone does not arm");
        // An opt-in file with anything but the exact "on" content (for
        // example one a failed delete overwrote with "off") is off.
        std::fs::write(optin_file(&data), OPTIN_OFF).unwrap();
        assert!(!optin_recorded(&data), "off content is not recorded as on");
        start(&dir, &data, true);
        test_support::wait_idle();
        assert!(!test_support::allowed(), "a non-on opt-in file does not arm");
        record_optin(&data);
        // Both present and no revocation marker: on.
        start(&dir, &data, true);
        test_support::wait_idle();
        assert!(test_support::allowed(), "both together arm the session");
        record_crash_at(&dir, "rust_panic", &sample_frames());
        assert_eq!(calls.load(Ordering::SeqCst), 1, "armed session sends");
        // Revocation deletes the opt-in file first; even with the protected
        // copy still on, the next start is off.
        revoke(&dir, &data);
        assert!(!optin_recorded(&data), "revoke deleted the opt-in file");
        assert!(revocation_marked(&data));
        start(&dir, &data, true);
        test_support::wait_idle();
        assert!(!test_support::allowed(), "revoked profile stays off at the next start");
    }

    #[test]
    fn revocation_reports_durable_failure_but_a_failed_delete_overwrites_the_opt_in_with_off() {
        let dir = dir("crash-revoke-durable");
        let data = data_dir(&dir);
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let _rt = test_support::install(
            move |_body: &str, _cancel: &Arc<Cancel>| {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(202)
            },
            true,
            false,
        );
        // Delete fails (test hook), the marker write fails (a directory sits
        // there): the overwrite with "off" is the one durable step left.
        record_optin(&data);
        std::fs::create_dir_all(revoked_marker(&data)).unwrap();
        test_support::fail_optin_delete(true);
        let durable = revoke(&dir, &data);
        test_support::fail_optin_delete(false);
        assert!(durable, "the overwrite with off is durable");
        assert_eq!(std::fs::read(optin_file(&data)).unwrap(), OPTIN_OFF);
        assert!(!optin_recorded(&data), "off content is not recorded as on");
        assert!(!revocation_marked(&data), "the marker write still failed");
        start(&dir, &data, true);
        test_support::wait_idle();
        assert!(!test_support::allowed(), "the next start is off from the off file");
        assert_eq!(calls.load(Ordering::SeqCst), 0, "nothing is sent");

        // All filesystem steps fail: the session is still off now, and the
        // result says it is not durable.
        record_optin(&data);
        std::fs::remove_file(optin_file(&data)).unwrap();
        std::fs::create_dir_all(optin_file(&data)).unwrap();
        let durable = revoke(&dir, &data);
        assert!(!durable, "no durable step succeeded");
        assert!(!test_support::allowed(), "the session is off at once");
    }

    #[test]
    fn revocation_marker_keeps_the_next_start_off_until_a_successful_opt_in() {
        let dir = dir("crash-marker");
        let data = data_dir(&dir);
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let _rt = test_support::install(
            move |_body: &str, _cancel: &Arc<Cancel>| {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(202)
            },
            true,
            false,
        );
        let report = build_report("rust_panic", &sample_frames());
        let path = write_pending(&dir, &report, 0).unwrap();
        revoke(&dir, &data);
        // Even asked to start on, the marker forces the switch off.
        start(&dir, &data, true);
        test_support::wait_idle();
        assert!(!test_support::allowed(), "marker forces off at start");
        assert!(pending_files(&dir).is_empty() && !path.exists());
        record_crash_at(&dir, "rust_panic", &sample_frames());
        assert_eq!(calls.load(Ordering::SeqCst), 0, "nothing sent while marked revoked");
        // A successful protected opt-in deletes the marker and arms.
        arm(&dir, &data);
        assert!(!revocation_marked(&data), "opt-in cleared the marker");
        start(&dir, &data, true);
        test_support::wait_idle();
        assert!(test_support::allowed());
        record_crash_at(&dir, "rust_panic", &sample_frames());
        assert_eq!(calls.load(Ordering::SeqCst), 1, "armed after the new opt-in");
    }

    #[test]
    fn queued_reports_are_validated_before_sending_and_bad_ones_are_deleted() {
        let dir = dir("crash-validate");
        let data = data_dir(&dir);
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let _rt = test_support::install(
            move |_body: &str, _cancel: &Arc<Cancel>| {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(202)
            },
            true,
            false,
        );
        let good = build_report("rust_panic", &sample_frames());
        let write_raw = |tag: &str, value: serde_json::Value| -> PathBuf {
            let p = pending_dir(&dir).join(format!("{tag}.json"));
            std::fs::create_dir_all(pending_dir(&dir)).unwrap();
            std::fs::write(&p, serde_json::to_vec(&value).unwrap()).unwrap();
            p
        };
        let mut with_message = good.clone();
        with_message.stack = "thread 'main' panicked at supersecret user text".into();
        let p1 = write_raw("message", serde_json::json!({"report": with_message, "attempts": 0}));
        let mut with_key = good.clone();
        with_key.stack = "heffy::foo::sk-or-v1-0123456789abcdef".into();
        let p2 = write_raw("key", serde_json::json!({"report": with_key, "attempts": 0}));
        let mut bad_id = good.clone();
        bad_id.report_id = "not-a-uuid".into();
        let p3 = write_raw("id", serde_json::json!({"report": bad_id, "attempts": 0}));
        let mut extra = serde_json::to_value(&good).unwrap();
        extra
            .as_object_mut()
            .unwrap()
            .insert("typed_text".into(), serde_json::json!("hello"));
        let p4 = write_raw("extra", serde_json::json!({"report": extra, "attempts": 0}));
        let p5 = write_raw(
            "wrapper",
            serde_json::json!({"report": good, "attempts": 0, "extra": 1}),
        );
        let mut bad_arch = good.clone();
        bad_arch.arch = "C:\\Users\\Anna".into();
        let p6 = write_raw("arch", serde_json::json!({"report": bad_arch, "attempts": 0}));
        for p in [&p1, &p2, &p3, &p4, &p5, &p6] {
            assert!(p.exists());
        }
        record_optin(&data);
        start(&dir, &data, true);
        test_support::wait_idle();
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "invalid queued reports were never sent"
        );
        for p in [p1, p2, p3, p4, p5, p6] {
            assert!(!p.exists(), "{} was deleted", p.display());
        }
    }

    #[test]
    fn a_fake_key_and_the_users_name_in_text_are_redacted() {
        let stack = concat!(
            "thread 'main' panicked at src/x.rs:1:2\n",
            "key sk-or-v1-0123456789abcdef0123456789abcdef0123456789abcdef leaked\n",
            "openai sk-proj-abcdefghijklmnopqrstuvwx and gsk_abcdefghijklmnopqrstuvwx\n",
            "Authorization: Bearer abcdef1234567890\n",
            "x-api-key: supersecretvalue123\n",
            "https://bob:hunter2pass@proxy.example:8080/v1?api_key=anothersecret99&key=querysecret42\n",
            "password=hunter2 password: \"s3cr3t-pass\"\n",
            "at C:\\Users\\Anna Petrova\\AppData\\Roaming\\Heffy\\settings.json:14\n",
            "at /home/anna/.config/heffy.json:3\n",
            "long random token a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p6\n",
            "plain words: ModuleNotFoundError No module named 'heffy'\n"
        );
        let out = redact(stack);
        for secret in [
            "sk-or-v1",
            "sk-proj-abcdefghijklmnopqrstuvwx",
            "gsk_abcdefghijklmnopqrstuvwx",
            "abcdef1234567890",
            "supersecretvalue123",
            "hunter2pass",
            "anothersecret99",
            "querysecret42",
            "s3cr3t-pass",
            "Anna",
            "anna",
            "a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p6",
        ] {
            assert!(!out.contains(secret), "{secret} leaked in:\n{out}");
        }
        assert!(out.contains("[redacted]") && out.contains("[user]"), "{out}");
        assert!(
            out.contains("ModuleNotFoundError"),
            "plain error words stay readable: {out}"
        );
        assert!(out.contains("C:\\Users\\[user]\\AppData"), "{out}");
        assert!(out.contains("/home/[user]/"), "{out}");
        // Extra configured key values are scrubbed too.
        let extra = redact_with(
            "bearer value is my-custom-key-value-1234 here",
            &["my-custom-key-value-1234".into()],
        );
        assert!(!extra.contains("my-custom-key-value-1234"), "{extra}");
        assert!(extra.contains(MARK));
        // Frames built from messages, paths or keys keep only real frames.
        let r = build_report(
            "rust_panic",
            &frames(&[
                "thread 'main' panicked at secret message",
                "C:\\Users\\Anna\\x.rs:1",
                "sk-or-v1-0123456789abcdef0123456789",
                "heffy_app::main+0x1",
            ]),
        );
        assert_eq!(r.stack, "heffy_app::main+0x1");
        assert!(!r.stack.contains("Anna") && !r.stack.contains("secret") && !r.stack.contains("sk-"));
    }

    #[test]
    fn the_report_id_is_a_random_uuid_v4() {
        let a = new_report_id();
        let b = new_report_id();
        assert!(is_uuid_v4(&a) && is_uuid_v4(&b), "{a} {b}");
        assert_ne!(a, b);
    }

    #[test]
    fn only_the_one_shared_crash_host_list_is_allowlisted() {
        let hosts = crash_hosts();
        let host = crash_host().expect("one crash host in the shared JSON allowlist");
        assert_eq!(hosts, vec![host.clone()], "the shared list carries the one crash host");
        // The Rust allowlist is the same JSON file Python's egress reads.
        let raw: serde_json::Value = serde_json::from_str(EGRESS_HOSTS_JSON).unwrap();
        assert_eq!(
            raw["crash_reports"],
            serde_json::json!([host]),
            "EGRESS_HOSTS_JSON is the authoritative list"
        );
        let source = include_str!("../../../src/heffy/safety/egress_hosts.json");
        assert_eq!(EGRESS_HOSTS_JSON, source);
        assert!(allowed_host(&host));
        assert!(allowed_host(&host.to_lowercase()));
        assert!(!allowed_host(""));
        assert!(!allowed_host("evil.example"));
        assert!(!allowed_host(&format!("{host}.evil.example")));
        assert!(!allowed_host(&format!("sub.{host}")));
        let cancel = Arc::new(Cancel::new(current_state()));
        assert!(send_endpoint("evil.example", CRASH_PATH, "{}", &cancel).is_err());
        assert!(send_endpoint(&host, "/other", "{}", &cancel).is_err());
    }

    #[test]
    fn the_server_readme_names_the_same_host() {
        let readme = include_str!("../../../server/crash-reports/README.md");
        let host = crash_host().expect("one crash host");
        assert!(
            readme.contains(&format!("CRASH_HOST={host}")),
            "the README and the shared allowlist JSON agree"
        );
    }

    #[test]
    fn a_brain_exit_with_code_zero_records_nothing_and_a_nonzero_exit_sends_only_frames() {
        assert_eq!(brain_error_code(0), None);
        assert_eq!(brain_error_code(7).as_deref(), Some("brain_exit_7"));
        let dir = dir("crash-brain-exit");
        let (addr, rx, server) = fake_server(202);
        let _rt = test_support::install(transport_to(addr), true, false);
        record_brain_exit(&dir, 0);
        assert!(!reports_dir(&dir).join(LOCAL_REPORT).exists());
        assert!(pending_files(&dir).is_empty());
        record_brain_exit(&dir, 7);
        let (_head, body) = rx.recv_timeout(Duration::from_secs(5)).expect("one request");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["error_code"], "brain_exit_7");
        assert_eq!(v["stack"], "heffy_brain::process_exit+0x7");
        let _ = server.join();
    }

    #[test]
    fn backtrace_parsing_keeps_frames_only_and_drops_messages_and_paths() {
        let text = concat!(
            "thread 'main' panicked at secret panic message: C:\\Users\\Anna\\x.rs\n",
            "   0: std::backtrace_rs::backtrace::libunwind::trace\n",
            "             at /rustc/abc/library/backtrace/src/lib.rs:117:9\n",
            "   1: heffy_app::crash_report::tests::backtrace+0x1a\n",
            "             at C:\\Users\\Anna\\work\\crash_report.rs:1:2\n",
            "   2: core::fmt::Debug::fmt\n",
            "   3: <unknown>\n",
            "   4: 0x7ff612345678\n"
        );
        let out = frames_from_backtrace(text);
        assert_eq!(
            out,
            vec![
                "std::backtrace_rs::backtrace::libunwind::trace",
                "heffy_app::crash_report::tests::backtrace+0x1a",
                "core::fmt::Debug::fmt",
            ]
        );
        assert!(
            !out.iter()
                .any(|f| f.contains("Anna") || f.contains("secret") || f.contains("panic"))
        );
    }

    #[test]
    fn a_huge_stack_is_capped_by_serialized_json_bytes_below_64_kib() {
        let huge: Vec<String> = (0..500)
            .map(|i| {
                format!(
                    "heffy_app::module_{i}::very_long_symbol_name_{}+0x{:x}",
                    "x".repeat(150),
                    i
                )
            })
            .collect();
        let r = build_report("rust_panic", &huge);
        let serialized = serde_json::to_string(&r).unwrap();
        assert!(serialized.len() <= MAX_BODY_BYTES, "body is {} bytes", serialized.len());
        assert!(valid_report(&r), "capped report is still valid");
        // And the capped report goes out instead of being deleted as oversized.
        let dir = dir("crash-cap");
        let data = data_dir(&dir);
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let _rt = test_support::install(
            move |body: &str, _cancel: &Arc<Cancel>| {
                assert!(body.len() <= MAX_BODY_BYTES);
                c.fetch_add(1, Ordering::SeqCst);
                Ok(202)
            },
            true,
            false,
        );
        let path = write_pending(&dir, &r, 0).unwrap();
        record_optin(&data);
        start(&dir, &data, true);
        test_support::wait_idle();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "capped report was sent");
        assert!(!path.exists());
    }

    #[test]
    fn strict_offline_keeps_crash_reports_on_this_pc() {
        let dir = dir("crash-offline");
        let data = data_dir(&dir);
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let _rt = test_support::install(
            move |_body: &str, _cancel: &Arc<Cancel>| {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(202)
            },
            true,
            true,
        );
        let stale = build_report("rust_panic", &sample_frames());
        let path = write_pending(&dir, &stale, 0).unwrap();
        record_crash_at(&dir, "rust_panic", &sample_frames());
        record_optin(&data);
        start(&dir, &data, true);
        test_support::wait_idle();
        assert_eq!(calls.load(Ordering::SeqCst), 0, "strict offline blocks every upload");
        assert!(
            !path.exists() && pending_files(&dir).is_empty(),
            "nothing waits while offline"
        );
        assert!(
            reports_dir(&dir).join(LOCAL_REPORT).exists(),
            "the local report is kept"
        );
    }

    #[test]
    fn long_unicode_profile_paths_are_scrubbed_without_panicking_in_a_subprocess() {
        if std::env::var("HEFFY_CRASH_UNICODE_CHILD").is_ok() {
            // More than 128 UTF-8 bytes in the account name, so a byte cap
            // would have cut inside a character.
            let name = "Александра".repeat(12);
            let text = format!("at C:\\Users\\{name}\\AppData\\file.rs:1 and /home/{name}/.config/x");
            let out = redact(&text);
            assert!(out.contains("C:\\Users\\[user]\\AppData\\file.rs:1"), "{out}");
            assert!(out.contains("/home/[user]/.config/x"), "{out}");
            assert!(!out.contains("Александра"), "{out}");
            return;
        }
        let exe = std::env::current_exe().unwrap();
        let out = std::process::Command::new(exe)
            .args([
                "--exact",
                "crash_report::tests::long_unicode_profile_paths_are_scrubbed_without_panicking_in_a_subprocess",
                "--nocapture",
            ])
            .env("HEFFY_CRASH_UNICODE_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "child failed: {}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_transport_disables_redirects_and_tls_failures_are_send_failures() {
        let reject = TcpListener::bind("127.0.0.1:0").unwrap();
        let reject_addr = reject.local_addr().unwrap();
        reject.set_nonblocking(true).unwrap();
        let redirector = TcpListener::bind("127.0.0.1:0").unwrap();
        let redirect_addr = redirector.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = redirector.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let reply = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://{reject_addr}/v1/crash\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        let result = send_request("127.0.0.1", redirect_addr.port(), false, CRASH_PATH, "{}", None);
        let _ = handle.join();
        // The 302 is returned as the final response, never followed.
        assert_eq!(result, Ok(302), "the redirect was refused as the final response");
        std::thread::sleep(Duration::from_millis(80));
        assert!(reject.accept().is_err(), "the redirect target was never contacted");
        // A failed policy call is a send failure.
        assert!(require_option(0).is_err(), "WinHttpSetOption failure is a send failure");
        // A real WinHTTP session accepts the no-redirect and TLS policy.
        let session = open_test_session().expect("session opens with the policy");
        let _ = session;
    }

    #[cfg(windows)]
    fn open_test_session() -> Result<(), String> {
        #[link(name = "winhttp")]
        unsafe extern "system" {
            fn WinHttpOpen(
                agent: *const u16,
                access_type: u32,
                proxy: *const u16,
                proxy_bypass: *const u16,
                flags: u32,
            ) -> WinHandle;
        }
        let agent: Vec<u16> = "Heffy-crash-report/test"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let session = unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        if session.is_null() {
            return Err("no session".into());
        }
        let guard = WinGuard::new(session);
        unsafe { apply_transport_policy(guard.raw()) }
    }
}
