//! Error classes, bounded retry and the per-stage result file for updates.
//!
//! A short network hiccup or a GitHub rate limit must not end in a vague
//! failure. The update worker retries only the failures a retry can fix —
//! [`ErrorClass::Offline`], [`ErrorClass::RateLimited`] (deferring until the
//! server's `Retry-After` deadline), [`ErrorClass::Timeout`] and
//! [`ErrorClass::HttpServer`] — three attempts, the backoff growing 2 s, 8 s
//! and 30 s, with jitter. A hash, size or signature failure is never retried.
//!
//! The controller then writes one record per stage to
//! `%LOCALAPPDATA%\Heffy\update-result.json` through
//! [`record_update_result`], and the panel shows one next action chosen by
//! [`action_for`].

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde::Serialize;

use super::folder::create_new_file;

/// Why an update attempt failed. Only the transient classes are retried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorClass {
    /// The network could not be reached at all.
    Offline,
    /// GitHub (or a mirror) is limiting requests.
    RateLimited,
    /// The request did not answer in time.
    Timeout,
    /// The server answered with an error it might recover from (a 5xx, an
    /// unreadable answer).
    HttpServer,
    /// The signed manifest is not valid.
    BadManifest,
    /// The downloaded bytes do not match the signed SHA-256.
    HashMismatch,
    /// The downloaded bytes are not the signed size.
    SizeMismatch,
    /// The manifest is not signed by Heffy's update key.
    BadSignature,
    /// Windows' permission prompt was declined (ERROR_CANCELLED).
    UacDeclined,
    /// The installer was cancelled by the person (msiexec exit 1602).
    MsiCancelled,
    /// The installer itself failed to run.
    MsiFailed,
    /// Anything else: not a known failure, never retried.
    Other,
}

impl ErrorClass {
    /// The name written to `update-result.json` and shown in the report.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorClass::Offline => "offline",
            ErrorClass::RateLimited => "rate_limited",
            ErrorClass::Timeout => "timeout",
            ErrorClass::HttpServer => "http_server",
            ErrorClass::BadManifest => "bad_manifest",
            ErrorClass::HashMismatch => "hash_mismatch",
            ErrorClass::SizeMismatch => "size_mismatch",
            ErrorClass::BadSignature => "bad_signature",
            ErrorClass::UacDeclined => "uac_declined",
            ErrorClass::MsiCancelled => "msi_cancelled",
            ErrorClass::MsiFailed => "msi_failed",
            ErrorClass::Other => "other",
        }
    }

    /// The class a name (`error_class` in the brain's JSON answer, `kind` in
    /// its source) stands for. An unknown name is not guessed from the text.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "offline" => Self::Offline,
            "rate_limited" => Self::RateLimited,
            "timeout" => Self::Timeout,
            "http_server" => Self::HttpServer,
            "bad_manifest" => Self::BadManifest,
            "hash_mismatch" => Self::HashMismatch,
            "size_mismatch" => Self::SizeMismatch,
            "bad_signature" => Self::BadSignature,
            "uac_declined" => Self::UacDeclined,
            "msi_cancelled" => Self::MsiCancelled,
            "msi_failed" => Self::MsiFailed,
            "other" => Self::Other,
            _ => return None,
        })
    }

    /// True for the failures a retry can fix.
    pub fn transient(self) -> bool {
        matches!(
            self,
            ErrorClass::Offline | ErrorClass::RateLimited | ErrorClass::Timeout | ErrorClass::HttpServer
        )
    }
}

/// One stage of the update flow, named in the result file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Check,
    Download,
    Verify,
    Install,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Check => "check",
            Stage::Download => "download",
            Stage::Verify => "verify",
            Stage::Install => "install",
        }
    }
}

/// The single next action the panel and Settings show after a stage ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The failure may clear on a re-check: try again.
    Retry,
    /// An ordinary answer (nothing to do): check again later.
    CheckAgain,
    /// This copy cannot install, or the signed update was refused as not
    /// genuine: the person goes to the releases page.
    OpenReleases,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Retry => "retry",
            Action::CheckAgain => "check_again",
            Action::OpenReleases => "open_releases",
        }
    }
}

/// Pick the one next action for an update view. `class` is the classified
/// error when the stage failed, `None` otherwise.
pub fn action_for(class: Option<ErrorClass>, can_install: bool, _message: &str) -> Action {
    match class {
        Some(ErrorClass::BadSignature) => Action::OpenReleases,
        Some(_) if !can_install => Action::OpenReleases,
        Some(_) => Action::Retry,
        None => Action::CheckAgain,
    }
}

/// Three attempts in total; the backoff before the second and third.
pub const ATTEMPTS: usize = 3;
/// 2 s, 8 s: the backoff before each retry. A server that says to wait longer
/// with `Retry-After` is waited for exactly as long as it asks — its deadline
/// is honoured in full, however long it is.
pub const BACKOFF_SECS: [u64; 2] = [2, 8];

/// Classify the brain's error text, or the worker's own error, into one of
/// the [`ErrorClass`] classes. The order matters: a content or signature
/// failure is terminal and is matched before the transient kinds.
pub fn classify(message: &str) -> ErrorClass {
    let m = message.to_lowercase();
    if m.contains("not signed") || m.contains("signature") {
        return ErrorClass::BadSignature;
    }
    if m.contains("sha-256") || m.contains("does not match the signed manifest") || m.contains("no longer matches") {
        return ErrorClass::HashMismatch;
    }
    if m.contains("larger than") || m.contains("stopped early") {
        return ErrorClass::SizeMismatch;
    }
    if m.contains("manifest is not valid") || m.contains("older version") || m.contains("go back to an older") {
        return ErrorClass::BadManifest;
    }
    if m.contains("limiting requests") || m.contains("try again in an hour") {
        return ErrorClass::RateLimited;
    }
    if m.contains("did not answer")
        || m.contains("timed out")
        || m.contains("did not finish in time")
        || m.contains("timeout")
    {
        return ErrorClass::Timeout;
    }
    if m.contains("could not reach")
        || m.contains("connection")
        || m.contains("secure connection")
        || m.contains("network")
    {
        return ErrorClass::Offline;
    }
    if m.contains("github answered") || m.contains("not readable") {
        return ErrorClass::HttpServer;
    }
    if m.contains("uac") {
        return ErrorClass::UacDeclined;
    }
    if m.contains("1602") || m.contains("cancelled the installer") || m.contains("cancelled in the installer") {
        return ErrorClass::MsiCancelled;
    }
    if m.contains("msiexec") || m.contains("installer") {
        return ErrorClass::MsiFailed;
    }
    ErrorClass::Other
}

/// The structured error class the brain's last JSON line carries, if any.
/// The app retries by this class, never by guessing from the words again: a
/// 400 answer says "GitHub answered 400" but is not a server problem.
pub fn error_class_of(stdout: &str) -> Option<ErrorClass> {
    let line = stdout.lines().rev().map(str::trim).find(|l| l.starts_with('{'))?;
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    ErrorClass::from_name(v.get("error_class")?.as_str()?)
}

/// The `Retry-After` seconds the brain reported in its last JSON line, if any.
/// Seconds may be fractional; they are waited exactly, never rounded down.
pub fn retry_after_of(stdout: &str) -> Option<f64> {
    let line = stdout.lines().rev().map(str::trim).find(|l| l.starts_with('{'))?;
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let seconds = v.get("retry_after")?.as_f64()?;
    (seconds.is_finite() && seconds >= 0.0).then_some(seconds)
}

/// One failed attempt, as [`retry`] reports it.
#[derive(Clone, Debug)]
pub struct Failure {
    pub class: ErrorClass,
    /// The `Retry-After` the server sent, in seconds, if any.
    pub retry_after: Option<f64>,
    pub message: String,
}

/// Run `op` up to [`ATTEMPTS`] times. After a transient failure the loop
/// waits the backoff for that attempt (2 s, then 8 s), and a server's
/// `Retry-After` deadline in full when it is longer, through `sleep`; a
/// non-transient failure returns at once. Returns the first success or the
/// last failure.
pub fn retry<T>(
    mut op: impl FnMut(usize) -> Result<T, Failure>,
    sleep: &mut dyn FnMut(Duration),
) -> Result<T, Failure> {
    let mut last = Failure {
        class: ErrorClass::Other,
        retry_after: None,
        message: String::new(),
    };
    for attempt in 0..ATTEMPTS {
        match op(attempt) {
            Ok(v) => return Ok(v),
            Err(f) => {
                if !f.class.transient() {
                    return Err(f);
                }
                last = f;
                // No wait after the last attempt: the loop returns right after.
                if attempt + 1 < ATTEMPTS {
                    let mut wait = Duration::from_secs(BACKOFF_SECS[attempt.min(BACKOFF_SECS.len() - 1)]);
                    if let Some(ra) = last.retry_after
                        && let Ok(deadline) = Duration::try_from_secs_f64(ra)
                    {
                        wait = wait.max(deadline);
                    }
                    sleep(wait);
                }
            }
        }
    }
    Err(last)
}

/// One attempt of one stage, as [`retry`] reports it to the controller,
/// which writes it to the result file (see [`record_update_result`]).
#[derive(Clone, Debug, PartialEq)]
pub struct AttemptRecord {
    /// 1 for the first attempt of the stage, then 2, 3…
    pub attempt: usize,
    pub ok: bool,
    pub class: ErrorClass,
    pub message: String,
    /// The version the attempt is about, when it is known.
    pub version: String,
    /// When the attempt ended (Unix seconds).
    pub at: f64,
    /// Which checks completed on this attempt (set from the real outcome,
    /// never guessed from an error class).
    pub verified_signature: bool,
    pub verified_sha256: bool,
    pub verified_size: bool,
}

/// The result file, `%LOCALAPPDATA%\Heffy\update-result.json`.
pub const RESULT_FILE: &str = "update-result.json";

/// One stage's outcome, written by [`record_update_result`]. The format is
/// documented in `docs/releasing-updates.md`.
#[derive(Serialize)]
pub struct Attempt<'a> {
    pub stage: &'a str,
    pub attempt: usize,
    pub error_class: &'a str,
    pub ok: bool,
    pub message: String,
    pub current: String,
    pub version: String,
    pub started: f64,
    pub at: f64,
}

/// What a record says beyond the attempt itself: its reason code, which
/// checks passed, and whether a restart is due or the person declined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordMeta {
    pub reason: String,
    pub verified_signature: bool,
    pub verified_sha256: bool,
    pub verified_size: bool,
    pub reboot: bool,
    pub declined: bool,
}

impl RecordMeta {
    /// The honest best reading of an attempt that carries no explicit meta.
    /// An install failure before the checks passed claims nothing verified.
    pub fn derived(a: &Attempt<'_>) -> RecordMeta {
        let class = a.error_class;
        let declared = matches!(class, "declined" | "uac_declined" | "msi_cancelled");
        let install_passed = a.stage == "install"
            && (a.ok || matches!(class, "msi_failed" | "uac_declined" | "declined" | "msi_cancelled"));
        let file_ok = a.ok && matches!(a.stage, "download" | "verify");
        // A check answer verified the manifest's signature only when it
        // actually checked one: an "available" or "no build" answer names a
        // checked manifest. "Up to date" and "no key" return before any
        // signature check, so they never claim one.
        let m = a.message.trim();
        let checked_manifest = a.ok
            && a.stage == "check"
            && ((m.starts_with("Heffy ") && m.ends_with(" is available."))
                || m.contains(" has no build for this computer ("));
        let sig = install_passed || file_ok || checked_manifest;
        let sha = install_passed || file_ok;
        let size = install_passed || file_ok;
        let declined = declared
            || (a.stage == "install"
                && !a.ok
                && (a.message.to_lowercase().contains("declined")
                    || a.message.to_lowercase().contains("cancelled the installer")));
        let reboot = a.message.contains("3010") || class == "reboot_required";
        let reason = if !a.ok {
            if class == "msi_cancelled" {
                "msi_cancelled".to_string()
            } else if declined {
                "declined".to_string()
            } else if class.is_empty() {
                "failed".to_string()
            } else {
                class.to_string()
            }
        } else if a.stage == "install" || class == "updated" {
            "updated".to_string()
        } else {
            "ok".to_string()
        };
        RecordMeta {
            reason,
            verified_signature: sig,
            verified_sha256: sha,
            verified_size: size,
            reboot,
            declined,
        }
    }
}

/// One record read back from `update-result.json`, only the known fields.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateRecord {
    pub stage: String,
    pub attempt: usize,
    pub ok: bool,
    pub reason: String,
    pub error_class: String,
    pub message: String,
    pub from: String,
    pub to: String,
    pub started: f64,
    pub at: f64,
    pub verified_signature: bool,
    pub verified_sha256: bool,
    pub verified_size: bool,
    pub reboot: bool,
    pub declined: bool,
    pub previous: Option<Box<UpdateRecord>>,
}

impl UpdateRecord {
    /// The record that is the last update outcome: a successful startup
    /// verification shows the install outcome it kept beside it, when there is
    /// one. A failed verification is the outcome itself.
    pub fn effective(&self) -> &UpdateRecord {
        if self.stage == "verify"
            && self.ok
            && let Some(p) = &self.previous
            && p.stage == "install"
        {
            return p;
        }
        self
    }

    /// The one plain sentence Settings shows for this result.
    pub fn sentence(&self) -> String {
        let r = self.effective();
        let to = r.to.trim();
        let from = r.from.trim();
        if r.ok {
            if r.stage == "install" || r.reason == "updated" {
                let on = short_date(r.at);
                let date = if on.is_empty() {
                    String::new()
                } else {
                    format!(" on {on}")
                };
                let base = if !from.is_empty() && from != to && !to.is_empty() {
                    format!("Updated from {from} to {to}{date}")
                } else if !to.is_empty() {
                    format!("Updated Heffy to {to}{date}")
                } else {
                    format!("Updated{date}")
                };
                return if r.reboot {
                    format!("{base}, and Windows needs a restart.")
                } else {
                    ensure_period(&base)
                };
            }
            let m = r.message.trim();
            if !m.is_empty() {
                return ensure_period(m);
            }
            return "The update finished.".into();
        }
        let about = if to.is_empty() {
            "The update".to_string()
        } else {
            format!("The update to {to}")
        };
        let code = if !r.reason.is_empty() {
            r.reason.as_str()
        } else {
            r.error_class.as_str()
        };
        match code {
            "declined" | "uac_declined" => {
                format!("{about} was not installed because the Windows permission prompt was declined.")
            }
            "msi_cancelled" => format!("{about} was cancelled in the installer."),
            "hash_mismatch" => format!("{about} failed because the download did not match its signature."),
            "size_mismatch" => {
                format!("{about} failed because the download was not the size its signature says.")
            }
            "bad_signature" => format!("{about} failed because it was not signed by Heffy's update key."),
            "msi_failed" => format!("{about} failed because the installer stopped with an error."),
            "bad_manifest" => format!("{about} failed because its release information was not valid."),
            _ => {
                let m = r.message.trim();
                if !m.is_empty() {
                    ensure_period(m)
                } else if !r.error_class.is_empty() {
                    format!("{about} failed because of {}.", r.error_class.replace('_', " "))
                } else {
                    format!("{about} failed.")
                }
            }
        }
    }
}

fn ensure_period(text: &str) -> String {
    let t = text.trim();
    if t.ends_with('.') || t.ends_with('!') || t.ends_with('?') {
        t.to_string()
    } else {
        format!("{t}.")
    }
}

/// `19 Dec`, the date part of the result sentence (UTC, like all app times).
fn short_date(at: f64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if !at.is_finite() || at <= 0.0 {
        return String::new();
    }
    let secs = at.trunc() as i64;
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    if year <= 0 || !(1..=12).contains(&month) {
        return String::new();
    }
    format!("{day} {}.", MONTHS[(month - 1) as usize])
}

fn parse_record(v: &serde_json::Value) -> Option<UpdateRecord> {
    let obj = v.as_object()?;
    let stage = obj.get("stage")?.as_str()?.to_string();
    let ok = obj.get("ok")?.as_bool()?;
    let attempt = obj.get("attempt").and_then(|x| x.as_u64()).unwrap_or(1) as usize;
    let error_class = obj
        .get("error_class")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let message = obj.get("message").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let from = obj
        .get("from")
        .or_else(|| obj.get("current"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let to = obj
        .get("to")
        .or_else(|| obj.get("version"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let started = obj.get("started").and_then(|x| x.as_f64()).unwrap_or(0.0);
    let at = obj.get("at").and_then(|x| x.as_f64()).unwrap_or(0.0);
    // Older records have no reason or verified flags: read them the same
    // honest way an attempt without explicit meta is read.
    let legacy = Attempt {
        stage: &stage,
        attempt,
        error_class: &error_class,
        ok,
        message: message.clone(),
        current: from.clone(),
        version: to.clone(),
        started,
        at,
    };
    let fallback = RecordMeta::derived(&legacy);
    let reason = obj
        .get("reason")
        .and_then(|x| x.as_str())
        .map(String::from)
        .unwrap_or(fallback.reason);
    let verified = obj.get("verified").and_then(|x| x.as_object());
    let flag = |name: &str, or: bool| {
        verified
            .and_then(|o| o.get(name))
            .and_then(|b| b.as_bool())
            .unwrap_or(or)
    };
    let previous = obj.get("previous").and_then(parse_record).map(Box::new);
    Some(UpdateRecord {
        stage,
        attempt,
        ok,
        reason,
        error_class,
        message,
        from,
        to,
        started,
        at,
        verified_signature: flag("signature", fallback.verified_signature),
        verified_sha256: flag("sha256", fallback.verified_sha256),
        verified_size: flag("size", fallback.verified_size),
        reboot: obj.get("reboot").and_then(|x| x.as_bool()).unwrap_or(fallback.reboot),
        declined: obj
            .get("declined")
            .and_then(|x| x.as_bool())
            .unwrap_or(fallback.declined),
        previous,
    })
}

/// Read the last update result from `local_dir\update-result.json`, only if
/// it is a real file of a sane size holding a known record. Never a link.
pub fn read_update_result(local_dir: &Path) -> Option<UpdateRecord> {
    parse_record(&result_json(local_dir)?)
}

/// Seconds since the Unix epoch, for the result file's `at` field.
pub fn now_unix() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// The fields of a result record that are copied when an install outcome is
/// kept beside a later startup verification.
const RESULT_FIELDS: [&str; 16] = [
    "schema",
    "from",
    "to",
    "stage",
    "attempt",
    "ok",
    "error_class",
    "reason",
    "verified",
    "reboot",
    "declined",
    "message",
    "current",
    "version",
    "started",
    "at",
];

fn only_install_record(v: &serde_json::Value) -> Option<serde_json::Value> {
    let obj = v.as_object()?;
    if obj.get("stage").and_then(|s| s.as_str()) != Some("install") {
        return None;
    }
    let mut kept = serde_json::Map::new();
    for k in RESULT_FIELDS {
        if let Some(val) = obj.get(k) {
            kept.insert(k.to_string(), val.clone());
        }
    }
    Some(serde_json::Value::Object(kept))
}

/// The most the result file may be; larger is not a record of ours.
pub const RESULT_MAX_BYTES: u64 = 64 * 1024;

/// The known JSON object in the existing result file, if it is a real file
/// of a sane size. Never a link.
///
/// On Windows the validated folder chain from the drive down to `Heffy` and
/// `updates` is held while the file beside it is read through one no-reparse
/// handle, and the byte cap is enforced on that same handle. When a plain
/// updates folder is missing or cannot be opened, the file beside it is still
/// read; a link on the chain still refuses the read.
#[cfg(windows)]
fn result_json(local_dir: &Path) -> Option<serde_json::Value> {
    let opened = super::Folder::open(local_dir, false);
    if opened.is_err() && super::folder::link_on_chain(local_dir) {
        return None;
    }
    let _held = opened.ok().flatten();
    let data = super::folder::read_plain_capped(&local_dir.join(RESULT_FILE), RESULT_MAX_BYTES)?;
    serde_json::from_slice(&data).ok()
}

#[cfg(not(windows))]
fn result_json(local_dir: &Path) -> Option<serde_json::Value> {
    use std::io::Read;
    let path = local_dir.join(RESULT_FILE);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.file_type().is_file() || meta.len() > RESULT_MAX_BYTES {
        return None;
    }
    let f = std::fs::File::open(&path).ok()?;
    let mut data = Vec::new();
    f.take(RESULT_MAX_BYTES + 1).read_to_end(&mut data).ok()?;
    if data.len() as u64 > RESULT_MAX_BYTES {
        return None;
    }
    serde_json::from_slice(&data).ok()
}

/// The install outcome in the existing result file, if it has one: a top-level
/// install record, or one already carried under `previous` by a verification.
/// Only the known result fields are kept, never arbitrary JSON from the file.
fn recorded_install(local_dir: &Path) -> Option<serde_json::Value> {
    let v = result_json(local_dir)?;
    match v.get("stage").and_then(|s| s.as_str()) {
        Some("install") => only_install_record(&v),
        Some("verify") => v.get("previous").and_then(only_install_record),
        _ => None,
    }
}

/// Write one stage's result to `local_dir\update-result.json`, replacing
/// whatever was there. A startup verification keeps a recorded install
/// outcome beside it under `previous`, so neither overwrites the other. The
/// file is for the diagnostics export and the next task; a failure to write
/// is reported to the caller, never fatal to the update itself. `error_class`
/// is omitted from the file when `ok` is true.
#[allow(dead_code)]
pub fn record_update_result(local_dir: &Path, a: &Attempt<'_>) -> Result<(), String> {
    let meta = RecordMeta::derived(a);
    record_update_result_with(local_dir, a, &meta)
}

/// The same write with the record's extra facts given explicitly (reason
/// code, verified flags, restart and decline), so they stay honest on the
/// install path where the caller knows exactly which checks passed.
pub fn record_update_result_with(local_dir: &Path, a: &Attempt<'_>, meta: &RecordMeta) -> Result<(), String> {
    let mut map = serde_json::Map::new();
    map.insert("schema".into(), 1.into());
    map.insert("from".into(), a.current.clone().into());
    map.insert("to".into(), a.version.clone().into());
    map.insert("stage".into(), a.stage.into());
    map.insert("attempt".into(), a.attempt.into());
    map.insert("ok".into(), a.ok.into());
    if !a.ok {
        map.insert("error_class".into(), a.error_class.into());
    }
    map.insert("reason".into(), meta.reason.clone().into());
    map.insert(
        "verified".into(),
        serde_json::json!({
            "signature": meta.verified_signature,
            "sha256": meta.verified_sha256,
            "size": meta.verified_size,
        }),
    );
    map.insert("reboot".into(), meta.reboot.into());
    map.insert("declined".into(), meta.declined.into());
    map.insert("message".into(), a.message.clone().into());
    map.insert("current".into(), a.current.clone().into());
    map.insert("version".into(), a.version.clone().into());
    map.insert("started".into(), a.started.into());
    map.insert("at".into(), a.at.into());
    if a.stage == "verify"
        && let Some(install) = recorded_install(local_dir)
    {
        map.insert("previous".into(), install);
    }
    let text = serde_json::to_vec(&serde_json::Value::Object(map)).map_err(|e| e.to_string())?;
    write_result_file(local_dir, &text)
}

/// Write the result file so that no link at its place can send the write
/// anywhere else: when the folders from the drive down to `local_dir` can be
/// opened they are held themselves (no junction, no symlink, none swapped
/// while they are held, see [`super::Folder::open`]), and the file is created
/// under a fresh, exclusive name and then moved over the old one — a link at
/// the old name is replaced, never written through. When a plain updates
/// folder is missing or cannot be opened, the file is still written beside
/// it; a link on the folder chain is still refused and writes nothing.
#[cfg(windows)]
fn write_result_file(local_dir: &Path, text: &[u8]) -> Result<(), String> {
    let opened = super::Folder::open(local_dir, true);
    if opened.is_err() && super::folder::link_on_chain(local_dir) {
        return Err(super::folder::REFUSED.into());
    }
    write_result_file_beside(local_dir, text, opened)
}

/// The same write where no validated folder chain exists (other systems):
/// an exclusive new temporary file, then a rename over the old name.
#[cfg(not(windows))]
fn write_result_file(local_dir: &Path, text: &[u8]) -> Result<(), String> {
    write_result_file_beside::<super::Folder>(local_dir, text, Ok(None))
}

/// Write the result file beside `local_dir\updates`, keeping a held folder
/// alive through the write when there is one. When the updates folder could
/// not be opened or was refused, `local_dir` is still created if needed and
/// the result file is written beside it, because the record is never worth
/// losing over the folder check.
pub(super) fn write_result_file_beside<H>(
    local_dir: &Path,
    text: &[u8],
    held: Result<Option<H>, String>,
) -> Result<(), String> {
    let _held = match held {
        Ok(Some(held)) => Some(held),
        Ok(None) | Err(_) => {
            std::fs::create_dir_all(local_dir).map_err(|e| e.to_string())?;
            None
        }
    };
    replace_new(&local_dir.join(RESULT_FILE), text)
}

/// Create `path` from a fresh, exclusive name and move it over: the temp
/// name cannot be planted in advance (it fails when the name exists in any
/// form), and the rename replaces a link at `path` without following it.
fn replace_new(path: &Path, text: &[u8]) -> Result<(), String> {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = path.parent().unwrap_or(path);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(
        ".{}-{}-{n}.tmp",
        RESULT_FILE.trim_end_matches(".json"),
        std::process::id()
    ));
    let res = (|| {
        let mut f = create_new_file(&tmp).map_err(|e| e.to_string())?;
        f.write_all(text).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        drop(f);
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// A cheap xorshift seeded from the wall clock, for jitter. Not cryptographic.
fn jitter_unit() -> u64 {
    thread_local! {
        static STATE: std::cell::Cell<u64> = std::cell::Cell::new(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x9E37_79B9_7F4A_7C15)
                | 1,
        );
    }
    STATE.with(|s| {
        let mut x = s.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        s.set(x);
        x
    })
}

/// Sleep `wait` plus a small random jitter (up to ~10%), so many Heffy copies
/// that failed together do not all retry at the same instant.
pub fn jittered_sleep(wait: Duration) {
    let nanos = wait.as_nanos().min(u128::from(u64::MAX)) as u64;
    let extra = nanos.saturating_mul(jitter_unit() % 11) / 100;
    std::thread::sleep(wait.saturating_add(Duration::from_nanos(extra)));
}
