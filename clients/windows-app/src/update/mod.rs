//! Built-in updates on Windows: the app's half (design: `src/heffy/update.py`).
//!
//! The brain proves a release: `update check|download|verify --json` checks
//! the Ed25519-signed `heffy-update.json` against the key shipped in the
//! install, refuses anything not newer than the installed Heffy, caps the
//! size and checks the SHA-256, over HTTPS to GitHub hosts only, with no
//! proxy from the environment (`http.client`, and
//! [`crate::brainhost::helper_env`] passes no proxy or `HEFFY_*`
//! variable). The app runs it as a helper (no key, no owner token), the way
//! it runs `speech-model`, and reads one JSON object.
//!
//! What the app adds:
//! - its own reading of that answer ([`parse`]): a version that is not
//!   strictly newer than this app's is refused here too, and a SHA-256, size
//!   and file name the brain reports must look right;
//! - the folder, `%LOCALAPPDATA%\Heffy\updates` ([`folder`]): every folder
//!   from the drive down is held and none may be a link, and only this user,
//!   Administrators and SYSTEM can change it. While Heffy runs as
//!   administrator nothing about updates runs at all;
//! - what is trusted across a restart: nothing the folder says by itself.
//!   The download keeps the signed manifest and its signature beside the
//!   installer, and every start and every install has the brain verify them
//!   again with the key in this build (`update verify`, no request), against
//!   the newer of this app's version and the installed one ([`msi`]);
//! - the install: the copy of `heffy.exe` that runs it ([`WAITER`], a name
//!   Windows' installer detection does not take for a setup program) starts
//!   with a minimal environment, holds the folder, the installer, the
//!   manifest and the signature so nobody can change them, has the brain
//!   verify them once more, checks the package's own ProductVersion, and
//!   only then starts `System32\msiexec.exe`, which gets the same minimal
//!   environment. The handles stay open until `msiexec` has finished.
//!
//! The app never restarts by itself. A downloaded update installs when the
//! person quits Heffy, or at once when they press Restart. If they decline
//! Windows' prompt, quitting no longer asks again until they press Restart.

pub mod folder;
pub mod msi;
pub mod retry;

use retry::{ErrorClass, Stage};

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub use folder::Folder;

/// This app's version: what an update must be strictly newer than.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// The manifest's name for this computer.
pub const PLATFORM: &str = "windows-x64";
/// The automatic check asks GitHub at most this often.
pub const CHECK_EVERY: f64 = 24.0 * 3600.0;
/// The first automatic check waits this long after Heffy starts.
pub const FIRST_CHECK_AFTER: Duration = Duration::from_secs(30);
/// A check that takes longer is stopped (the brain's own timeout is 10 s per request).
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(90);
/// A download that takes longer is stopped and its part file removed by the brain.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(45 * 60);
/// The same cap as the brain's `MAX_ASSET_BYTES`.
pub const MAX_ASSET_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// The brain's answer is one JSON line; more than this is not read.
pub const MAX_ANSWER_BYTES: u64 = 1 << 20;
/// The copy of heffy.exe that waits for the installer. No "update",
/// "setup", "install" or "patch" in it: Windows would take a program named
/// so, without an execution level in its manifest, for an installer and
/// ask for administrator rights (error 740 when started normally).
pub const WAITER: &str = "heffy-handoff.exe";
/// The signed manifest and its signature, kept beside the installer.
pub const MANIFEST: &str = "heffy-update.json";
pub const SIGNATURE: &str = "heffy-update.json.sig";
/// The person declined Windows' prompt for this version.
pub const DECLINED_FILE: &str = "declined.json";
/// The waiter's refusal reason for the app UI (`{"code": "..."}`): written
/// beside the updater and read once at the next start, so the person sees
/// the shared sentence and action instead of only a log line.
pub const REFUSAL_FILE: &str = "update-refusal.json";
/// When the last check finished.
pub const LAST_CHECK_FILE: &str = "last-check.json";
/// The waiter's command-line flag (handled in `main` before anything else).
pub const FINISH_FLAG: &str = "--finish-update";
pub const RELEASES_URL: &str = "https://github.com/arcticloud/heffy/releases";
/// Windows Installer: the person said no to the prompt.
pub const MSI_DECLINED: i32 = 1602;
/// Windows Installer: installed, and Windows should restart.
pub const MSI_RESTART_DUE: i32 = 3010;

pub const UNREADABLE: &str = "Heffy could not read the update check's answer. Try again later.";
pub const STOP_TASK_FIRST: &str = "Stop the current task first. Heffy closes to install the update.";
pub const NO_BRAIN: &str = "Heffy could not run its update check, because the brain is missing. Reinstall Heffy.";
pub const ADMIN: &str = "Heffy is running as administrator, so it does not check for or install updates. Start Heffy normally to update it.";
const GONE: &str = "The downloaded update is no longer there. Check for updates again.";

// ------------------------------------------------------------------ versions

/// MAJOR.MINOR.PATCH, each 0 or without leading zeros and at most six digits
/// (the brain's SEMVER), nothing else.
pub fn version(text: &str) -> Option<(u32, u32, u32)> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let mut n = [0u32; 3];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 6 || !p.bytes().all(|b| b.is_ascii_digit()) || (p.len() > 1 && p.starts_with('0'))
        {
            return None;
        }
        n[i] = p.parse().ok()?;
    }
    Some((n[0], n[1], n[2]))
}

/// A file name the brain may write: the manifest's ASSET_NAME, and an `.msi`.
pub fn safe_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 128
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
        && !name.contains("..")
        && name.to_ascii_lowercase().ends_with(".msi")
}

// ------------------------------------------------------------- the answer

/// A verified newer release (`check`), or a verified file on disk
/// (`download`, `verify`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub version: String,
    /// The installer's file name in the release (and in the updates folder).
    pub name: String,
    pub sha256: String,
    pub size: u64,
    pub notes_url: String,
    pub releases_url: String,
    /// Where `download` put it, or the file `verify` checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Available(Offer),
    Downloaded(Offer),
    /// The kept download verified again with this build's key.
    Verified(Offer),
    UpToDate(String),
    /// This build ships no update key: nothing can be verified, nothing was asked.
    NoKey(String),
    NoBuild(String),
    Failed(String),
}

#[derive(Deserialize)]
struct Raw {
    status: String,
    version: Option<String>,
    tag: Option<String>,
    platform: Option<String>,
    notes_url: Option<String>,
    releases_url: Option<String>,
    asset: Option<RawAsset>,
    path: Option<String>,
    message: Option<String>,
    error: Option<String>,
    #[serde(default)]
    verified: Option<RawVerified>,
}

#[derive(Deserialize)]
struct RawAsset {
    name: String,
    size: u64,
    sha256: String,
}

/// Only GitHub pages are opened from an answer.
fn github_url(u: Option<String>) -> String {
    u.filter(|u| u.starts_with("https://github.com/arcticloud/heffy/") && !u.contains(char::is_whitespace))
        .unwrap_or_else(|| RELEASES_URL.to_string())
}

/// The last `{...}` line `update check|download|verify --json` printed. Any
/// surprise is a plain failure; an offer that is not strictly newer than
/// `current`, or not for this computer, is refused here too.
pub fn parse(stdout: &str, current: &str) -> Outcome {
    let Some(line) = stdout.lines().rev().map(str::trim).find(|l| l.starts_with('{')) else {
        return Outcome::Failed(UNREADABLE.into());
    };
    let Ok(raw) = serde_json::from_str::<Raw>(line) else {
        return Outcome::Failed(UNREADABLE.into());
    };
    let say = |m: Option<String>, or: &str| m.filter(|m| !m.trim().is_empty()).unwrap_or_else(|| or.to_string());
    match raw.status.as_str() {
        "up_to_date" => Outcome::UpToDate(say(raw.message, "Heffy is up to date.")),
        "no_key" => Outcome::NoKey(say(raw.message, "This build cannot verify updates.")),
        "no_build" => Outcome::NoBuild(say(
            raw.message,
            "There is no Heffy build for this computer in the new release.",
        )),
        "error" => Outcome::Failed(say(raw.error, UNREADABLE)),
        st @ ("available" | "downloaded" | "verified") => {
            let (Some(v), Some(tag), Some(a)) = (raw.version, raw.tag, raw.asset) else {
                return Outcome::Failed(UNREADABLE.into());
            };
            if tag != format!("v{v}")
                || raw.platform.as_deref() != Some(PLATFORM)
                || !safe_name(&a.name)
                || !sha_hex(&a.sha256)
                || a.size == 0
                || a.size > MAX_ASSET_BYTES
            {
                return Outcome::Failed(UNREADABLE.into());
            }
            if !is_newer(&v, current) {
                return Outcome::Failed(format!(
                    "The update would not be newer than {current}, so it was refused."
                ));
            }
            let mut offer = Offer {
                version: v,
                name: a.name,
                sha256: a.sha256,
                size: a.size,
                notes_url: github_url(raw.notes_url),
                releases_url: github_url(raw.releases_url),
                path: None,
            };
            if st == "available" {
                return Outcome::Available(offer);
            }
            match raw.path.map(PathBuf::from) {
                Some(p) if p.is_absolute() && p.file_name().is_some_and(|f| f == offer.name.as_str()) => {
                    offer.path = Some(p);
                    if st == "verified" {
                        Outcome::Verified(offer)
                    } else {
                        Outcome::Downloaded(offer)
                    }
                }
                _ => Outcome::Failed(UNREADABLE.into()),
            }
        }
        _ => Outcome::Failed(UNREADABLE.into()),
    }
}

/// A download progress line on stderr: `{"progress": N, "total": M}`.
pub fn progress(line: &str) -> Option<f64> {
    #[derive(Deserialize)]
    struct P {
        progress: u64,
        total: u64,
    }
    let p: P = serde_json::from_str(line.trim()).ok()?;
    (p.total > 0).then(|| (p.progress as f64 / p.total as f64).clamp(0.0, 1.0))
}

pub fn check_args(current: &str) -> Vec<String> {
    [
        "update",
        "check",
        "--json",
        "--current",
        current,
        "--platform",
        PLATFORM,
    ]
    .map(String::from)
    .to_vec()
}

pub fn download_args(current: &str, dir: &Path) -> Vec<String> {
    let mut v = [
        "update",
        "download",
        "--json",
        "--progress",
        "--keep-manifest",
        "--current",
        current,
        "--platform",
        PLATFORM,
    ]
    .map(String::from)
    .to_vec();
    v.push("--to".into());
    v.push(dir.to_string_lossy().into_owned());
    v
}

pub fn verify_args(current: &str, dir: &Path) -> Vec<String> {
    let mut v = [
        "update",
        "verify",
        "--json",
        "--current",
        current,
        "--platform",
        PLATFORM,
    ]
    .map(String::from)
    .to_vec();
    v.push("--dir".into());
    v.push(dir.to_string_lossy().into_owned());
    v
}

/// The automatic check is due: on (the notice was seen, or turned on in
/// Settings), and a day since the last one (or a clock that went back).
pub fn due(auto: Option<bool>, last_check: f64, now: f64) -> bool {
    auto == Some(true) && (last_check <= 0.0 || now - last_check >= CHECK_EVERY || now < last_check)
}

// ------------------------------------------------------- the updates folder

/// `%LOCALAPPDATA%\Heffy\updates` for the app's local folder.
#[cfg(test)]
pub fn updates_dir(local_dir: &Path) -> PathBuf {
    folder::path_in(local_dir)
}

/// A verified download waiting to be installed. Held in memory only: after
/// a restart it comes from `update verify` again, never from a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Staged {
    pub version: String,
    pub name: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub notes_url: String,
}

impl Staged {
    pub fn of(o: &Offer) -> Staged {
        Staged {
            version: o.version.clone(),
            name: o.name.clone(),
            sha256: o.sha256.clone(),
            size: o.size,
            notes_url: o.notes_url.clone(),
        }
    }

    /// Well formed (it also comes from the waiter's command line).
    pub fn valid(&self) -> bool {
        version(&self.version).is_some()
            && safe_name(&self.name)
            && sha_hex(&self.sha256)
            && self.size > 0
            && self.size <= MAX_ASSET_BYTES
    }

    /// What stays in the folder with it.
    pub fn files(&self) -> [&str; 4] {
        [self.name.as_str(), MANIFEST, SIGNATURE, DECLINED_FILE]
    }
}

/// The version the kept manifest claims, unverified: only to tell whether a
/// kept download is worth verifying at all, or is installed already.
pub fn kept_version(f: &Folder) -> Option<String> {
    let raw = f.read(MANIFEST, 64 * 1024)?;
    let v: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    let s = v.get("version")?.as_str()?.to_string();
    version(&s).map(|_| s)
}

pub fn read_last_check(f: &Folder) -> f64 {
    f.read(LAST_CHECK_FILE, 4096)
        .and_then(|t| serde_json::from_slice::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("at").and_then(|a| a.as_f64()))
        .filter(|a| a.is_finite() && *a >= 0.0)
        .unwrap_or(0.0)
}

pub fn write_last_check(f: &Folder, at: f64) {
    let _ = f.write(LAST_CHECK_FILE, serde_json::json!({ "at": at }).to_string().as_bytes());
}

/// Records the fixed refusal code for the app UI: the next start reads it
/// and shows the shared sentence and one action. Only fixed words, never a
/// path or file contents.
pub fn write_refusal(f: &Folder, code: crate::preflight::Code) {
    let body = serde_json::json!({ "code": code.name() }).to_string();
    let _ = f.write(REFUSAL_FILE, body.as_bytes());
}

/// The refusal recorded by the waiter, if it is one of the two upgrade
/// refusals the shared table names.
pub fn read_refusal(f: &Folder) -> Option<crate::preflight::Code> {
    let raw = f.read(REFUSAL_FILE, 4096)?;
    let value: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    let code = crate::preflight::Code::from_name(value.get("code")?.as_str()?)?;
    matches!(
        code,
        crate::preflight::Code::OldVersionBlocksUpgrade | crate::preflight::Code::UacDeclined
    )
    .then_some(code)
}

/// The person declined Windows' prompt for `version`.
pub fn declined(f: &Folder, version: &str) -> bool {
    f.read(DECLINED_FILE, 4096)
        .and_then(|t| serde_json::from_slice::<serde_json::Value>(&t).ok())
        .is_some_and(|v| v.get("version").and_then(|x| x.as_str()) == Some(version))
}

// ------------------------------------------------------------- the worker

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateReq {
    Check {
        current: String,
    },
    /// Into `local`'s updates folder, with the signed manifest kept beside it.
    Download {
        current: String,
        local: PathBuf,
    },
    /// The kept download, verified again with this build's key.
    Verify {
        current: String,
        local: PathBuf,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateMsg {
    Checked(Outcome),
    Progress(f64),
    Downloaded(Outcome),
    Verified(Outcome),
    /// One attempt of one stage ended; the controller writes it to the
    /// result file (the number, the class, the versions, the times).
    Attempted(retry::Stage, retry::AttemptRecord),
}

pub trait UpdatePort {
    fn send(&mut self, req: UpdateReq);
    /// This copy is the installed one (Program Files\Heffy\bin\heffy.exe), so
    /// an update can replace it.
    fn can_install(&self) -> bool;
    /// Heffy runs elevated: updates are off entirely.
    fn elevated(&self) -> bool;
    /// Starts the waiter for `s` (see [`launch_in`]); the app quits after.
    fn launch(&mut self, local: &Path, s: &Staged, relaunch: bool) -> Result<(), String>;
}

/// One brain `update` command at a time, on its own thread.
pub struct UpdateWorker {
    tx: Sender<UpdateReq>,
    can_install: bool,
    elevated: bool,
}

impl UpdateWorker {
    pub fn spawn(
        out: Sender<crate::controller::ports::Internal>,
        wake: crate::controller::ports::Wake,
    ) -> Result<UpdateWorker, String> {
        use crate::controller::ports::Internal;
        let (tx, rx) = channel::<UpdateReq>();
        std::thread::Builder::new()
            .name("heffy-updates".into())
            .spawn(move || {
                let send = |m: UpdateMsg| {
                    if out.send(Internal::Update(m)).is_ok() {
                        wake();
                    }
                };
                let me = std::env::current_exe().unwrap_or_default();
                let installed = installed_here();
                while let Ok(req) = rx.recv() {
                    match req {
                        UpdateReq::Check { current } => {
                            let o = run_update(
                                &current,
                                || run_for(installed, &me, &check_args(&current), CHECK_TIMEOUT, &mut |_| {}),
                                &mut retry::jittered_sleep,
                                &mut |rec| send(UpdateMsg::Attempted(Stage::Check, rec)),
                            );
                            send(UpdateMsg::Checked(o));
                        }
                        UpdateReq::Download { current, local } => {
                            // Held for the whole download: no folder on the way can change.
                            let o = match Folder::open(&local, true) {
                                Ok(Some(f)) => run_update(
                                    &current,
                                    || {
                                        // Every attempt starts from zero: the bar
                                        // never keeps a previous attempt's lead, and
                                        // the panel is told so a retry resets at once.
                                        send(UpdateMsg::Progress(0.0));
                                        let mut last = -1.0;
                                        run_for(
                                            installed,
                                            &me,
                                            &download_args(&current, f.path()),
                                            DOWNLOAD_TIMEOUT,
                                            &mut |l| {
                                                if let Some(p) = progress(l)
                                                    && p - last >= 0.01
                                                {
                                                    last = p;
                                                    send(UpdateMsg::Progress(p));
                                                }
                                            },
                                        )
                                    },
                                    &mut retry::jittered_sleep,
                                    &mut |rec| send(UpdateMsg::Attempted(Stage::Download, rec)),
                                ),
                                Ok(None) => Outcome::Failed(folder::REFUSED.into()),
                                Err(e) => Outcome::Failed(e),
                            };
                            send(UpdateMsg::Downloaded(o));
                        }
                        UpdateReq::Verify { current, local } => {
                            let current = msi::newest(&current, msi::installed_version());
                            let o = match Folder::open(&local, false) {
                                Ok(Some(f)) => match hold_kept(&f) {
                                    // Held while the brain checks them: nobody swaps a file or points it at a link.
                                    Ok(_held) => run_update(
                                        &current,
                                        || {
                                            run_for(
                                                installed,
                                                &me,
                                                &verify_args(&current, f.path()),
                                                CHECK_TIMEOUT,
                                                &mut |_| {},
                                            )
                                        },
                                        &mut retry::jittered_sleep,
                                        &mut |rec| send(UpdateMsg::Attempted(Stage::Verify, rec)),
                                    ),
                                    Err(e) => Outcome::Failed(e),
                                },
                                Ok(None) => Outcome::Failed(GONE.into()),
                                Err(e) => Outcome::Failed(e),
                            };
                            send(UpdateMsg::Verified(o));
                        }
                    }
                }
            })
            .map_err(|e| format!("cannot start the update thread: {e}"))?;
        Ok(UpdateWorker {
            tx,
            can_install: installed_here(),
            elevated: folder::elevated(),
        })
    }
}

/// One brain `update` command, retried while its failure is transient (the
/// retry classes, backoff and injectable clock live in [`retry`]). `run` runs
/// the brain and returns its stdout or an error; a success is turned into an
/// [`Outcome`] here, so a brain answer of `status: error` is classified and
/// retried the same as a command that would not run. The class comes from the
/// brain's own `error_class` when it says one ([`retry::error_class_of`]),
/// and only a worker-side error or an older brain is judged by its words
/// ([`retry::classify`]). Every attempt — the last one included — is reported
/// through `report` with its number, class, message and time, so the
/// controller can write the real attempt to the result file; the worker only
/// retries, the controller records.
fn run_update(
    current: &str,
    mut run: impl FnMut() -> Result<String, String>,
    sleep: &mut dyn FnMut(Duration),
    report: &mut dyn FnMut(retry::AttemptRecord),
) -> Outcome {
    let result: Result<Outcome, retry::Failure> = retry::retry(
        |attempt| {
            let mut error_flags = (false, false, false);
            let r = match run() {
                Ok(out) => match parse(&out, current) {
                    Outcome::Failed(m) => {
                        error_flags = error_checks(&out);
                        Err(retry::Failure {
                            class: retry::error_class_of(&out).unwrap_or_else(|| retry::classify(&m)),
                            retry_after: retry::retry_after_of(&out),
                            message: m,
                        })
                    }
                    o => Ok(o),
                },
                Err(e) => Err(retry::Failure {
                    class: retry::classify(&e),
                    retry_after: None,
                    message: e,
                }),
            };
            // The record's time is when the attempt ended, not when it began.
            let at = retry::now_unix();
            let (ok, class, message, version, vsig, vsha, vsize) = match &r {
                Ok(o) => {
                    let (sig, sha, size) = outcome_checks(o);
                    (
                        true,
                        ErrorClass::Other,
                        outcome_text(o),
                        outcome_version(o),
                        sig,
                        sha,
                        size,
                    )
                }
                Err(f) => {
                    let (sig, sha, size) = error_flags;
                    (false, f.class, f.message.clone(), String::new(), sig, sha, size)
                }
            };
            report(retry::AttemptRecord {
                attempt: attempt + 1,
                ok,
                class,
                message,
                version,
                at,
                verified_signature: vsig,
                verified_sha256: vsha,
                verified_size: vsize,
            });
            r
        },
        sleep,
    );
    match result {
        Ok(o) => o,
        Err(f) => Outcome::Failed(f.message),
    }
}

/// Which checks actually completed for a successful outcome: a check that
/// names a release verified the manifest's signature only; a download or a
/// verification checked signature, SHA-256 and size; an "up to date" or
/// "no key" answer checked nothing before returning.
fn outcome_checks(o: &Outcome) -> (bool, bool, bool) {
    match o {
        Outcome::Available(_) | Outcome::NoBuild(_) => (true, false, false),
        Outcome::Downloaded(_) | Outcome::Verified(_) => (true, true, true),
        Outcome::UpToDate(_) | Outcome::NoKey(_) | Outcome::Failed(_) => (false, false, false),
    }
}

/// The one sentence an [`Outcome`] says to the person, as the result record
/// keeps it, and the version it is about.
fn outcome_text(o: &Outcome) -> String {
    match o {
        Outcome::Available(f) => format!("Heffy {} is available.", f.version),
        Outcome::Downloaded(f) => format!("Heffy {} is downloaded and verified.", f.version),
        Outcome::Verified(f) => format!("Heffy {} is verified again.", f.version),
        Outcome::UpToDate(m) | Outcome::NoKey(m) | Outcome::NoBuild(m) | Outcome::Failed(m) => m.clone(),
    }
}

fn outcome_version(o: &Outcome) -> String {
    match o {
        Outcome::Available(f) | Outcome::Downloaded(f) | Outcome::Verified(f) => f.version.clone(),
        _ => String::new(),
    }
}

impl UpdatePort for UpdateWorker {
    fn send(&mut self, req: UpdateReq) {
        let _ = self.tx.send(req);
    }
    fn can_install(&self) -> bool {
        self.can_install
    }
    fn elevated(&self) -> bool {
        self.elevated
    }
    fn launch(&mut self, local: &Path, s: &Staged, relaunch: bool) -> Result<(), String> {
        let sys = heffy_windows::win::system_dirs();
        let me = std::env::current_exe().map_err(|e| format!("Could not find Heffy's own program: {e}"))?;
        launch_in(
            &Launch {
                local: local.to_path_buf(),
                me,
                system32: PathBuf::from(&sys.system32),
                env: minimal_env(std::env::vars_os(), &sys),
                elevated: self.elevated,
            },
            s,
            relaunch,
            std::process::id(),
        )
    }
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Up to `cap` bytes of `r` as text. Past `cap` the rest is still read (and
/// dropped) so the writer never blocks on a full pipe, and the answer is an
/// error.
pub fn read_capped(r: &mut dyn Read, cap: u64) -> Result<String, String> {
    let mut buf = Vec::new();
    r.take(cap + 1)
        .read_to_end(&mut buf)
        .map_err(|_| UNREADABLE.to_string())?;
    if buf.len() as u64 > cap {
        let _ = std::io::copy(r, &mut std::io::sink());
        return Err(UNREADABLE.into());
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// The brain's `update ...` runs with no console window, in a kill-on-close
/// job, the helper environment (no key, no owner token, no proxy, no
/// `HEFFY_*`); it returns its stdout and each stderr line goes to `each`.
///
/// The brain to run for the update worker: on an installed copy only its own
/// bundled brain (`Launcher::installed`), never `heffy.exe` from PATH
/// (G3); a copy that is not installed searches as `Launcher::find` does.
fn launcher_for(
    installed: bool,
    exe: &Path,
    trusted: &dyn Fn(&Path) -> bool,
) -> Result<crate::brainhost::Launcher, String> {
    if installed {
        crate::brainhost::Launcher::installed(exe, trusted).map_err(|_| NO_BRAIN.to_string())
    } else {
        crate::brainhost::Launcher::find(exe).ok_or(NO_BRAIN.to_string())
    }
}

fn run_for(
    installed: bool,
    exe: &Path,
    args: &[String],
    timeout: Duration,
    each: &mut dyn FnMut(&str),
) -> Result<String, String> {
    let launcher = launcher_for(installed, exe, &heffy_windows::trust::only_trusted_can_write)?;
    run_with(launcher, args, timeout, each)
}

/// For the check that decides an install: only the install's own
/// brain at `exe` (`Launcher::installed`), never one found on PATH.
fn run_installed(exe: &Path, args: &[String], timeout: Duration, each: &mut dyn FnMut(&str)) -> Result<String, String> {
    let launcher = crate::brainhost::Launcher::installed(exe, &heffy_windows::trust::only_trusted_can_write)
        .map_err(|_| NO_BRAIN.to_string())?;
    run_with(launcher, args, timeout, each)
}

fn run_with(
    launcher: crate::brainhost::Launcher,
    args: &[String],
    timeout: Duration,
    each: &mut dyn FnMut(&str),
) -> Result<String, String> {
    let env = crate::brainhost::helper_env(std::env::vars_os(), &heffy_windows::win::system_dirs());
    let mut cmd = Command::new(&launcher.program);
    cmd.args(&launcher.prefix)
        .args(args)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = launcher.program.parent().filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    let _held = launcher.pin()?;
    let (mut child, _job): (Child, _) = heffy_windows::brain::spawn_contained(&mut cmd, CREATE_NO_WINDOW)
        .map_err(|e| format!("Could not run the update check ({e})."))?;
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || match stdout.as_mut() {
        Some(o) => read_capped(o, MAX_ANSWER_BYTES),
        None => Ok(String::new()),
    });
    let (ltx, lrx) = channel::<String>();
    if let Some(err) = child.stderr.take() {
        std::thread::spawn(move || {
            for l in BufReader::new(err).lines().map_while(Result::ok) {
                if ltx.send(l).is_err() {
                    break;
                }
            }
        });
    }
    let deadline = Instant::now() + timeout;
    let status = loop {
        for l in lrx.try_iter() {
            each(&l);
        }
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => break None,
        }
    };
    for l in lrx.try_iter() {
        each(&l);
    }
    let out = reader.join().unwrap_or_else(|_| Err(UNREADABLE.into()));
    match status {
        Some(_) => out,
        None => Err("The update check did not finish in time. Try again later.".into()),
    }
}

// ---------------------------------------------------------------- install

/// `<Program Files>\Heffy\bin\heffy.exe`, where the MSI always installs.
pub fn installed_exe() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        win::program_files().map(|p| p.join("Heffy").join("bin").join("heffy.exe"))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Where the waiter opens Heffy again after the restart. A test of the
/// real waiter must never be able to start the owner's installed Heffy,
/// so it gives its own target in its own environment; the production
/// handoff cannot carry the variable (the app starts the waiter with
/// `minimal_env`'s pinned names only), and [`reopen`] still opens the
/// target only when only trusted accounts can change it.
pub fn reopen_target() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(raw) = std::env::var_os("HEFFY_TEST_REOPEN_EXE") {
            // The test override is the only target once it is set. A
            // missing, non-file or UNC path is invalid: refuse and start
            // nothing — the real installed Heffy is never a fallback for
            // it, so a test of the waiter can never start it either.
            return test_reopen_target(&raw);
        }
        installed_exe()
    }
    #[cfg(not(windows))]
    {
        installed_exe()
    }
}

/// A test's own reopen target: a local drive path that is a real file.
/// Anything else — missing, a directory, a UNC path — is invalid and
/// refuses, so the waiter starts nothing.
#[cfg(windows)]
fn test_reopen_target(raw: &std::ffi::OsStr) -> Option<PathBuf> {
    let path = Path::new(raw);
    (heffy_windows::trust::local_path(path) && path.is_file()).then(|| path.to_path_buf())
}

/// This process is the installed heffy.exe (not a developer build, not the waiter).
pub fn installed_here() -> bool {
    let (Some(want), Ok(me)) = (installed_exe(), std::env::current_exe()) else {
        return false;
    };
    same_path(&want, &me)
}

fn same_path(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| {
        p.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('/', "\\")
            .to_lowercase()
    };
    n(a) == n(b)
}

/// The waiter's and `msiexec`'s environment: the system folders, the
/// profile folders Windows needs, temp, and PATH = System32. No proxy, no
/// `__COMPAT_LAYER`, no `HEFFY_*`, no key, nothing else from the app.
pub fn minimal_env(
    base: impl IntoIterator<Item = (OsString, OsString)>,
    sys: &heffy_windows::open::SystemDirs,
) -> Vec<(OsString, OsString)> {
    const FROM_BASE: [&str; 5] = ["LOCALAPPDATA", "APPDATA", "USERPROFILE", "TEMP", "TMP"];
    let drive = |v: &OsString| heffy_windows::trust::local_path(Path::new(v));
    let mut env: Vec<(OsString, OsString)> = Vec::new();
    for (k, v) in base {
        let upper = k.to_string_lossy().to_uppercase();
        if FROM_BASE.contains(&upper.as_str()) && drive(&v) && !env.iter().any(|(e, _)| e.eq_ignore_ascii_case(&k)) {
            env.push((k, v));
        }
    }
    if heffy_windows::trust::local_path(Path::new(&sys.windows))
        && heffy_windows::trust::local_path(Path::new(&sys.system32))
    {
        env.push(("SystemRoot".into(), sys.windows.clone().into()));
        env.push(("windir".into(), sys.windows.clone().into()));
        env.push(("SystemDrive".into(), sys.windows[..2].to_string().into()));
        env.push(("PATH".into(), sys.system32.clone().into()));
    } else {
        env.push(("PATH".into(), "".into()));
    }
    env
}

/// `msiexec /i <file> /passive /norestart`: the installer's progress bar,
/// Windows' own permission prompt, no question of ours and never a restart
/// of the computer. `System32\msiexec.exe` by full path.
pub fn msiexec_command(system32: &Path, msi: &Path) -> (PathBuf, Vec<OsString>) {
    (
        system32.join("msiexec.exe"),
        vec![
            "/i".into(),
            msi.as_os_str().to_owned(),
            "/passive".into(),
            "/norestart".into(),
        ],
    )
}

/// The waiter's arguments.
pub fn waiter_args(s: &Staged, relaunch: bool, app_pid: u32) -> Vec<String> {
    let mut v = vec![
        FINISH_FLAG.to_string(),
        "--wait-pid".into(),
        app_pid.to_string(),
        "--file".into(),
        s.name.clone(),
        "--version".into(),
        s.version.clone(),
        "--sha256".into(),
        s.sha256.clone(),
        "--size".into(),
        s.size.to_string(),
    ];
    if relaunch {
        v.push("--relaunch".into());
    }
    v
}

/// Reads the waiter's arguments back; anything unexpected is refused.
pub fn parse_waiter_args(args: &[String]) -> Result<(Staged, bool, Option<u32>), String> {
    let mut s = Staged {
        version: String::new(),
        name: String::new(),
        sha256: String::new(),
        size: 0,
        notes_url: String::new(),
    };
    let mut relaunch = false;
    let mut wait = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "--file" => s.name = val()?,
            "--version" => s.version = val()?,
            "--sha256" => s.sha256 = val()?,
            "--size" => s.size = val()?.parse().map_err(|_| "--size is not a number".to_string())?,
            "--relaunch" => relaunch = true,
            "--wait-pid" => wait = Some(val()?.parse().map_err(|_| "--wait-pid is not a number".to_string())?),
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    if !s.valid() {
        return Err("the update to install is not described correctly".into());
    }
    Ok((s, relaunch, wait))
}

/// SHA-256 of everything `r` reads, and how many bytes; stops past `cap`.
pub fn hash_reader(r: &mut dyn Read, cap: u64) -> Result<(String, u64), String> {
    let mut h = sha::Sha256::new()?;
    let mut buf = vec![0u8; 1 << 20];
    let mut n = 0u64;
    loop {
        let got = r
            .read(&mut buf)
            .map_err(|e| format!("Could not read the update: {e}"))?;
        if got == 0 {
            break;
        }
        n += got as u64;
        if n > cap {
            return Err("The update is larger than the signed manifest says, so it was not installed.".into());
        }
        h.update(&buf[..got])?;
    }
    Ok((h.finish()?, n))
}

/// The installer, the manifest and its signature, opened in the held
/// folder so nobody can change, rename or delete them while held, each
/// passing the owner and DACL rule, and the installer's size and SHA-256
/// matching `s`. Keep the returned handles until `msiexec` has finished.
pub fn hold_update(f: &Folder, s: &Staged) -> Result<Vec<std::fs::File>, String> {
    if !s.valid() {
        return Err("The update to install is not described correctly.".into());
    }
    let refuse =
        "The updates folder or the downloaded installer can be changed by other accounts, so it was not installed.";
    let mut msi = f.hold(&s.name).map_err(|_| refuse)?;
    let (hash, size) = hash_reader(&mut msi, s.size)?;
    if size != s.size || hash != s.sha256 {
        return Err("The downloaded installer no longer matches the signed manifest, so it was not installed.".into());
    }
    let missing = "The signed manifest is missing beside the update, so it was not installed.";
    let manifest = f.hold(MANIFEST).map_err(|_| missing)?;
    let sig = f.hold(SIGNATURE).map_err(|_| missing)?;
    Ok(vec![msi, manifest, sig])
}

/// Holds the kept manifest, its signature and every installer in the folder
/// (nobody can change them meanwhile), refusing a link among them: the
/// brain re-checks these files by name, and it must never be sent to a file
/// or a network share the name only points at (R1-5).
pub fn hold_kept(f: &Folder) -> Result<Vec<std::fs::File>, String> {
    let mut held = Vec::new();
    for name in f.names() {
        if name.eq_ignore_ascii_case(MANIFEST)
            || name.eq_ignore_ascii_case(SIGNATURE)
            || name.to_lowercase().ends_with(".msi")
        {
            held.push(f.hold(&name)?);
        }
    }
    Ok(held)
}

/// What the waiter needs from the app (tests give their own).
pub struct Launch {
    /// `%LOCALAPPDATA%\Heffy`.
    pub local: PathBuf,
    /// The program copied as the waiter: this heffy.exe.
    pub me: PathBuf,
    pub system32: PathBuf,
    /// The waiter's whole environment ([`minimal_env`]).
    pub env: Vec<(OsString, OsString)>,
    pub elevated: bool,
}

/// Hands the staged update to the waiter and returns: a copy of `me` in the
/// held updates folder (checked byte for byte against `me` while held),
/// started with the update's description and the minimal environment. The
/// app quits right after.
pub fn launch_in(l: &Launch, s: &Staged, relaunch: bool, app_pid: u32) -> Result<(), String> {
    if l.elevated {
        return Err(ADMIN.into());
    }
    let f = Folder::open(&l.local, false)?.ok_or(GONE)?;
    // The installer is checked here first, so a bad file never starts anything.
    drop(hold_update(&f, s)?);
    let refuse = "The update helper could not be prepared safely, so nothing was installed.";
    f.remove(WAITER);
    {
        let mut src = std::fs::File::open(&l.me).map_err(|e| format!("Could not prepare the update: {e}"))?;
        let mut dst = f.create_new(WAITER).map_err(|_| refuse)?;
        std::io::copy(&mut src, &mut dst).map_err(|e| format!("Could not prepare the update: {e}"))?;
    }
    let mut held = f.hold(WAITER).map_err(|_| refuse)?;
    let (want, _) = hash_reader(&mut std::fs::File::open(&l.me).map_err(|e| e.to_string())?, u64::MAX)?;
    let (got, _) = hash_reader(&mut held, u64::MAX)?;
    if want != got {
        return Err(refuse.into());
    }
    let mut cmd = Command::new(f.path().join(WAITER));
    cmd.args(waiter_args(s, relaunch, app_pid))
        .env_clear()
        .envs(l.env.iter().cloned())
        .current_dir(&l.system32)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Not in the app's kill-on-close job (it outlives the app), no console.
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB);
    }
    let started = cmd.spawn().or_else(|_| {
        // Started inside a job that allows no breakaway: the waiter then ends
        // with that job, which is still after this app has quit.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.spawn()
    });
    started.map_err(|e| format!("Could not start the update: {e}"))?;
    drop(held);
    Ok(())
}

/// What the waiter needs to install (tests give their own).
pub struct Finish<'a> {
    pub local: PathBuf,
    pub system32: PathBuf,
    /// heffy.exe to open again after Restart.
    pub installed: Option<PathBuf>,
    /// The installed Heffy's version (Windows Installer), if any.
    pub installed_version: Option<String>,
    pub elevated: bool,
    /// `msiexec`'s environment ([`minimal_env`]).
    pub env: Vec<(OsString, OsString)>,
    /// The environment Heffy opens again with: the person's own.
    pub reopen_env: Vec<(OsString, OsString)>,
    /// `update verify` on the folder against a version (the brain, with this build's key).
    pub verify: &'a dyn Fn(&Path, &str) -> Outcome,
    /// Starts the installer elevated under Windows' permission prompt and
    /// waits for it: `Ok(exit)` is `msiexec`'s own exit code, `Err(error)`
    /// is the Win32 error of the elevated launch itself (`ERROR_CANCELLED`
    /// 1223 when the person declined the prompt). Production uses
    /// [`launch_elevated_real`]; tests give a fake launcher so no UAC prompt
    /// ever shows.
    #[allow(clippy::type_complexity)]
    pub launch_elevated: &'a dyn Fn(&Path, &[OsString], &[(OsString, OsString)]) -> Result<i32, u32>,
}

/// The waiter (`heffy-handoff.exe --finish-update ...`), see [`finish_in`].
/// Its exit code is the truth about the handoff: msiexec's own 0 (done) or
/// 3010 (done, a restart of Windows is due), or a quiet 0 when the person
/// said no to the prompt. Everything else failed — staging gone, the last
/// check refused, msiexec failed — and says so instead of leaving the
/// handoff silently half-done.
pub fn finish(args: &[String]) -> Result<i32, String> {
    let (s, relaunch, app) = parse_waiter_args(args)?;
    // The app quits right after starting this; the installer would end it
    // anyway, but it gets to save its history first.
    if let Some(pid) = app {
        wait_for_exit(pid, Duration::from_secs(30));
    }
    let sys = heffy_windows::win::system_dirs();
    let installed = reopen_target();
    let brain = installed.clone();
    let verify = move |dir: &Path, current: &str| -> Outcome {
        let Some(exe) = brain.as_deref() else {
            return Outcome::Failed(NO_BRAIN.into());
        };
        match run_installed(exe, &verify_args(current, dir), CHECK_TIMEOUT, &mut |_| {}) {
            Ok(out) => parse(&out, current),
            Err(e) => Outcome::Failed(e),
        }
    };
    let env = minimal_env(std::env::vars_os(), &sys);
    let f = Finish {
        local: crate::settings::local_dir(),
        system32: PathBuf::from(&sys.system32),
        installed,
        installed_version: msi::installed_version(),
        elevated: folder::elevated(),
        // Only a restart opens Heffy again; nothing reads the user's block otherwise.
        reopen_env: if relaunch {
            win_env::user_env().unwrap_or_else(|| env.clone())
        } else {
            env.clone()
        },
        env,
        verify: &verify,
        launch_elevated: &launch_elevated_real,
    };
    match finish_in(&s, relaunch, &f) {
        Ok(Some(0)) => Ok(0),
        Ok(Some(MSI_RESTART_DUE)) => Ok(MSI_RESTART_DUE),
        Ok(Some(MSI_DECLINED)) => Ok(0),
        Ok(_) => Err("The update was not installed.".into()),
        Err(e) => Err(e),
    }
}

/// Records the waiter's refusal for the app UI: the shared diagnostic line
/// in `update.log` and the same fixed code in [`REFUSAL_FILE`], so the next
/// start shows the sentence and its action instead of only a log line.
fn refuse(folder: &Folder, code: crate::preflight::Code) {
    folder.log(&crate::preflight::diagnostic(code));
    write_refusal(folder, code);
}

/// One command-line argument quoted by the rules `ShellExecuteExW`'s
/// `lpParameters` string is parsed with (`CommandLineToArgvW`).
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty()
        && !arg
            .chars()
            .any(|c| matches!(c, ' ' | '\t' | '"' | '\n' | '\r' | '\x0b'))
    {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// The `lpParameters` string for `ShellExecuteExW`: every argument quoted.
pub fn shell_parameters(args: &[OsString]) -> String {
    args.iter()
        .map(|a| quote_arg(&a.to_string_lossy()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// ShellExecuteExW reports a refused UAC prompt as `HRESULT_FROM_WIN32(1223)`
/// (`0x800704C7`); the raw Win32 error may come through `GetLastError` too.
/// Returns the Win32 error code, keeping `ERROR_CANCELLED` (1223) exact.
pub fn win32_error(hr: i32, last_error: u32) -> u32 {
    let hr = hr as u32;
    if (hr & 0xFFFF_0000) == 0x8007_0000 {
        hr & 0xFFFF
    } else if last_error != 0 {
        last_error
    } else {
        1
    }
}

/// Starts the installer elevated through Windows' own permission prompt
/// (`ShellExecuteExW` with `runas`) and waits for it to end. `Ok(code)` is
/// `msiexec`'s exit code; `Err(error)` is the Win32 error of the elevated
/// launch itself, `ERROR_CANCELLED` (1223) when the person declined the
/// prompt. The elevated copy inherits this waiter's environment, which
/// `launch_in` already trimmed to the minimal set; `_env` is the same list
/// the tests hand their fake launcher.
#[cfg(windows)]
pub fn launch_elevated_real(program: &Path, args: &[OsString], _env: &[(OsString, OsString)]) -> Result<i32, u32> {
    use windows::Win32::Foundation::{CloseHandle, GetLastError};
    use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};

    let file = HSTRING::from(program.as_os_str());
    let params = HSTRING::from(shell_parameters(args));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: both strings stay live for the call and hProcess is an owned
    // process handle on success, closed below.
    if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
        // SAFETY: GetLastError is only read here after the failed call.
        let last = unsafe { GetLastError() }.0;
        return Err(win32_error(e.code().0, last));
    }
    if info.hProcess.is_invalid() {
        // The shell reported success without a process to wait for.
        return Err(0);
    }
    let mut exit: u32 = 0;
    // SAFETY: the live process handle waits for the installer to end, then
    // its exit code is read and the handle closed once.
    let read = unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        let got = GetExitCodeProcess(info.hProcess, &mut exit).is_ok();
        let _ = CloseHandle(info.hProcess);
        got
    };
    if read { Ok(exit as i32) } else { Err(1) }
}

#[cfg(not(windows))]
pub fn launch_elevated_real(_program: &Path, _args: &[OsString], _env: &[(OsString, OsString)]) -> Result<i32, u32> {
    Err(1)
}

/// Holds the folder, the installer, the manifest and the signature; the
/// brain verifies them with this build's key against the newer of this
/// app's and the installed version, and they must be the update the app
/// handed over; the package's own ProductVersion must be that version. Only
/// then `msiexec` is started elevated, with everything still held. After
/// Restart the installed Heffy opens again. Returns `msiexec`'s exit code,
/// or None when nothing was installed.
pub fn finish_in(s: &Staged, relaunch: bool, f: &Finish) -> Result<Option<i32>, String> {
    if f.elevated {
        // Nothing is touched, not even the log.
        return Ok(None);
    }
    let folder = match Folder::open(&f.local, false) {
        Ok(Some(folder)) => folder,
        _ => {
            reopen(relaunch, f, &|_| {});
            return Ok(None);
        }
    };
    let log = |m: &str| folder.log(m);
    let held = match check_before_install(&folder, s, f) {
        Ok(h) => h,
        Err(e) => {
            let class = retry::classify(&e).as_str();
            let attempt = retry::Attempt {
                stage: retry::Stage::Install.as_str(),
                attempt: 1,
                error_class: class,
                ok: false,
                message: e.clone(),
                current: CURRENT.to_string(),
                version: s.version.clone(),
                started: retry::now_unix(),
                at: retry::now_unix(),
            };
            // The check before install failed: none of its three checks is
            // claimed as passed on this attempt.
            let meta = retry::RecordMeta {
                reason: class.to_string(),
                verified_signature: false,
                verified_sha256: false,
                verified_size: false,
                reboot: false,
                declined: false,
            };
            let _ = retry::record_update_result_with(&f.local, &attempt, &meta);
            // The signed verifier refuses a staged update that is not newer
            // than what is installed (or runs); that rejection is classified
            // as the shared reason, with its sentence and action in the log
            // and for the app UI. The verification itself is never weakened.
            let current = msi::newest(CURRENT, f.installed_version.clone());
            if downgrade_rejected(&s.version, &current) {
                refuse(&folder, crate::preflight::Code::OldVersionBlocksUpgrade);
            } else {
                log(&format!("not installed: {e}"));
            }
            reopen(relaunch, f, &log);
            return Ok(None);
        }
    };
    let (program, margs) = msiexec_command(&f.system32, &folder.path().join(&s.name));
    log(&format!("installing Heffy {}", s.version));
    let install_started = retry::now_unix();
    let launched = (f.launch_elevated)(&program, &margs, &f.env);
    drop(held);
    // The elevated launch itself tells a declined UAC prompt: ShellExecuteExW
    // fails with ERROR_CANCELLED (1223). msiexec's own exit codes are never
    // read as UAC: 1602 stays the person's cancellation (declined.json), and
    // 1925 is an installer error that only marks the update as not installed.
    let mut blocked = None;
    let code = match launched {
        Ok(code) => {
            log(&format!("msiexec ended with {code}"));
            code
        }
        Err(error) => match crate::preflight::upgrade_outcome(Err(error)) {
            Some(code) => {
                refuse(&folder, code);
                blocked = Some(code);
                error as i32
            }
            None => {
                log(&format!("the installer did not start (Windows error {error})"));
                -1
            }
        },
    };
    // 0 done, 3010 done (a restart of Windows is due), 1602 the person said no
    // in the installer; anything else (policy, a failed package, no msiexec,
    // a declined permission prompt) did not install it, and quitting must not
    // start it again every time (G7).
    let uac_declined = blocked == Some(crate::preflight::Code::UacDeclined);
    let msi_cancelled = code == MSI_DECLINED && !uac_declined;
    let declined = uac_declined || msi_cancelled;
    let (ok, class, message) = if code == 0 || code == MSI_RESTART_DUE {
        (true, "", format!("msiexec finished with {code}."))
    } else if uac_declined {
        (
            false,
            ErrorClass::UacDeclined.as_str(),
            "The person declined Windows' permission prompt.".to_string(),
        )
    } else if msi_cancelled {
        (
            false,
            ErrorClass::MsiCancelled.as_str(),
            "The person cancelled the installer.".to_string(),
        )
    } else {
        (
            false,
            ErrorClass::MsiFailed.as_str(),
            format!("msiexec failed with exit code {code}."),
        )
    };
    let attempt = retry::Attempt {
        stage: retry::Stage::Install.as_str(),
        attempt: 1,
        error_class: class,
        ok,
        message,
        current: CURRENT.to_string(),
        version: s.version.clone(),
        started: install_started,
        at: retry::now_unix(),
    };
    // The installer ran only after check_before_install passed the signature,
    // SHA-256 and size checks; the record says so.
    let meta = retry::RecordMeta {
        reason: if ok {
            "updated".into()
        } else if msi_cancelled {
            "msi_cancelled".into()
        } else if uac_declined {
            "declined".into()
        } else {
            ErrorClass::MsiFailed.as_str().into()
        },
        verified_signature: true,
        verified_sha256: true,
        verified_size: true,
        reboot: code == MSI_RESTART_DUE,
        declined,
    };
    let _ = retry::record_update_result_with(&f.local, &attempt, &meta);
    if code != 0 && code != MSI_RESTART_DUE {
        let _ = folder.write(
            DECLINED_FILE,
            serde_json::json!({ "version": s.version }).to_string().as_bytes(),
        );
    }
    reopen(relaunch, f, &log);
    Ok(Some(code))
}

/// A staged update that is not strictly newer than what is installed (or
/// runs) is refused by the signed verifier (`parse`); the rejection is
/// classified here so the shared reason table can name it.
pub fn downgrade_rejected(staged: &str, current: &str) -> bool {
    !is_newer(staged, current)
}

fn check_before_install(folder: &Folder, s: &Staged, f: &Finish) -> Result<Vec<std::fs::File>, String> {
    let held = hold_update(folder, s)?;
    let current = msi::newest(CURRENT, f.installed_version.clone());
    let want = folder.path().join(&s.name);
    match (f.verify)(folder.path(), &current) {
        Outcome::Verified(o)
            if Staged::of(&o)
                == Staged {
                    notes_url: o.notes_url.clone(),
                    ..s.clone()
                }
                && o.path.as_deref().is_some_and(|p| same_path(p, &want)) => {}
        Outcome::Failed(m) => return Err(m),
        _ => return Err("The update failed its last check, so it was not installed.".into()),
    }
    version_preflight(folder, s)?;
    Ok(held)
}

/// The package's own `ProductVersion` must be the staged version. Shared by
/// the waiter's final check before running `msiexec` and by Repair's check
/// before it hands the kept installer to the waiter.
pub fn version_preflight(folder: &Folder, s: &Staged) -> Result<(), String> {
    let want = folder.path().join(&s.name);
    match msi::package_version(&want) {
        Some(v) if v == s.version => Ok(()),
        _ => Err("The installer's own version is not the signed one, so it was not installed.".into()),
    }
}

/// The same version preflight for the retained package in `local_dir`'s
/// updates folder (Repair runs it before starting the waiter).
pub fn retained_version_preflight(local_dir: &Path, s: &Staged) -> Result<(), String> {
    let folder = Folder::open(local_dir, false)?.ok_or(GONE)?;
    version_preflight(&folder, s)
}

/// Waits up to `max` for process `pid` to end (no wait if it is gone).
fn wait_for_exit(pid: u32, max: Duration) {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
        // SAFETY: a handle with SYNCHRONIZE only, closed after the wait.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                let _ = WaitForSingleObject(h, max.as_millis().min(u32::MAX as u128) as u32);
                let _ = CloseHandle(h);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, max);
    }
}

/// After Restart: the installed heffy.exe, if only trusted accounts can
/// change it, with the person's own environment.
fn reopen(relaunch: bool, f: &Finish, log: &dyn Fn(&str)) {
    if !relaunch {
        return;
    }
    let Some(exe) = f.installed.as_deref() else { return };
    if !heffy_windows::trust::only_trusted_can_write(exe) {
        log("Heffy was not opened again: its program is not where only administrators can change it");
        return;
    }
    let mut cmd = Command::new(exe);
    if let Some(d) = exe.parent() {
        cmd.current_dir(d);
    }
    match cmd
        .env_clear()
        .envs(f.reopen_env.iter().cloned())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(_) => log("opened Heffy again"),
        Err(e) => log(&format!("could not open Heffy again: {e}")),
    }
}

// ------------------------------------------------------------------ SHA-256

#[cfg(windows)]
mod sha {
    use windows::Win32::Security::Cryptography::{
        BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash,
        BCryptHashData,
    };

    /// Streaming SHA-256 with Windows' CNG.
    pub struct Sha256(BCRYPT_HASH_HANDLE);

    impl Sha256 {
        pub fn new() -> Result<Sha256, String> {
            let mut h = BCRYPT_HASH_HANDLE::default();
            // SAFETY: the pseudo handle of the SHA-256 provider; no object buffer (CNG allocates).
            let st = unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, None, None, 0) };
            if st.is_err() {
                return Err("SHA-256 is not available".into());
            }
            Ok(Sha256(h))
        }
        pub fn update(&mut self, data: &[u8]) -> Result<(), String> {
            // SAFETY: a live hash handle and a borrowed slice.
            let st = unsafe { BCryptHashData(self.0, data, 0) };
            if st.is_err() {
                Err("SHA-256 failed".into())
            } else {
                Ok(())
            }
        }
        pub fn finish(self) -> Result<String, String> {
            let mut out = [0u8; 32];
            // SAFETY: a live hash handle and a 32-byte output.
            let st = unsafe { BCryptFinishHash(self.0, &mut out, 0) };
            if st.is_err() {
                return Err("SHA-256 failed".into());
            }
            Ok(out.iter().map(|b| format!("{b:02x}")).collect())
        }
    }

    impl Drop for Sha256 {
        fn drop(&mut self) {
            // SAFETY: the handle made in new, destroyed once.
            unsafe {
                let _ = BCryptDestroyHash(self.0);
            }
        }
    }
}

#[cfg(not(windows))]
mod sha {
    pub struct Sha256;
    impl Sha256 {
        pub fn new() -> Result<Sha256, String> {
            Err("SHA-256 is checked on Windows only".into())
        }
        pub fn update(&mut self, _: &[u8]) -> Result<(), String> {
            Ok(())
        }
        pub fn finish(self) -> Result<String, String> {
            Err("SHA-256 is checked on Windows only".into())
        }
    }
}

// ------------------------------------------------------------ Windows bits

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::path::PathBuf;

    /// FOLDERID_ProgramFiles (the 64-bit Program Files for a 64-bit app).
    pub fn program_files() -> Option<PathBuf> {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
        // SAFETY: the returned string is freed with CoTaskMemFree.
        unsafe {
            let p = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const c_void));
            s.map(PathBuf::from)
        }
    }
}

/// The person's own environment, as Windows builds it for this account
/// (`CreateEnvironmentBlock`, nothing inherited from the app or the waiter):
/// what Heffy opens again with after Restart. `userenv.dll` is loaded from
/// System32 only, when needed.
mod win_env {
    use std::ffi::OsString;

    #[cfg(windows)]
    pub fn user_env() -> Option<Vec<(OsString, OsString)>> {
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
            fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
            fn GetCurrentProcess() -> *mut c_void;
            fn CloseHandle(handle: *mut c_void) -> i32;
        }
        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
        }
        type Create = unsafe extern "system" fn(*mut *mut c_void, *mut c_void, i32) -> i32;
        type Destroy = unsafe extern "system" fn(*mut c_void) -> i32;
        const TOKEN_QUERY: u32 = 0x0008;
        const TOKEN_DUPLICATE: u32 = 0x0002;
        let name: Vec<u16> = std::ffi::OsStr::new("userenv.dll")
            .encode_wide()
            .chain(Some(0))
            .collect();
        // SAFETY: System32's userenv.dll; the block is read up to its double
        // NUL and destroyed; the token is closed.
        unsafe {
            let m = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), 0x800);
            if m.is_null() {
                return None;
            }
            let c = GetProcAddress(m, c"CreateEnvironmentBlock".as_ptr().cast::<u8>());
            let d = GetProcAddress(m, c"DestroyEnvironmentBlock".as_ptr().cast::<u8>());
            if c.is_null() || d.is_null() {
                return None;
            }
            let (create, destroy): (Create, Destroy) = (
                std::mem::transmute::<*mut c_void, Create>(c),
                std::mem::transmute::<*mut c_void, Destroy>(d),
            );
            let mut token: *mut c_void = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut token) == 0 {
                return None;
            }
            let mut block: *mut c_void = std::ptr::null_mut();
            let ok = create(&mut block, token, 0) != 0;
            CloseHandle(token);
            if !ok || block.is_null() {
                return None;
            }
            let mut out = Vec::new();
            let mut p = block as *const u16;
            loop {
                let mut n = 0usize;
                while *p.add(n) != 0 {
                    n += 1;
                }
                if n == 0 {
                    break;
                }
                out.extend(split_entry(std::slice::from_raw_parts(p, n)));
                p = p.add(n + 1);
            }
            destroy(block);
            Some(out)
        }
    }

    #[cfg(windows)]
    /// One `NAME=value` entry of an environment block, split on the raw
    /// UTF-16 (a name may start with any letter, Cyrillic or accented ones
    /// included; there is no UTF-8 to slice). Entries like `=C:=C:\...` start
    /// with `=`: the name is what lies before the next `=`.
    pub fn split_entry(entry: &[u16]) -> Option<(OsString, OsString)> {
        use std::os::windows::ffi::OsStringExt;
        let i = entry
            .iter()
            .skip(1)
            .position(|&c| c == u16::from(b'='))
            .map(|i| i + 1)?;
        Some((OsString::from_wide(&entry[..i]), OsString::from_wide(&entry[i + 1..])))
    }

    #[cfg(not(windows))]
    pub fn user_env() -> Option<Vec<(OsString, OsString)>> {
        None
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
mod rejection_tests {
    use super::*;

    /// A staged update that is not newer than what is installed is refused
    /// by the signed verifier, and only that rejection carries the shared
    /// downgrade reason. UAC decline comes from the elevated launch result
    /// itself (ShellExecuteExW's ERROR_CANCELLED), never from an MSI exit
    /// code: 1602 stays the person's cancellation and 1925 is an installer
    /// error.
    #[test]
    fn a_downgrade_is_classified_on_the_rejection_path_and_verification_is_untouched() {
        assert!(downgrade_rejected("0.2.5", "0.2.6"));
        assert!(downgrade_rejected("0.2.6", "0.2.6"));
        assert!(!downgrade_rejected("0.2.7", "0.2.6"));
        assert_eq!(
            crate::preflight::upgrade_outcome(Err(crate::preflight::ERROR_CANCELLED)),
            Some(crate::preflight::Code::UacDeclined)
        );
        assert_eq!(crate::preflight::upgrade_outcome(Ok(1602)), None);
        assert_eq!(crate::preflight::upgrade_outcome(Ok(1925)), None);
        assert_eq!(crate::preflight::upgrade_outcome(Ok(0)), None);
    }

    /// ShellExecuteExW's parameter string and error mapping: the MSI path
    /// with spaces stays one quoted argument, and HRESULT_FROM_WIN32(1223)
    /// is recognised as ERROR_CANCELLED exactly.
    #[test]
    fn the_elevated_launch_quotes_arguments_and_keeps_the_cancel_error() {
        let args: Vec<OsString> = [
            "/i",
            r"C:\Users\a b\AppData\Local\Heffy\updates\Heffy-windows-x64.msi",
            "/passive",
            "/norestart",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        assert_eq!(
            shell_parameters(&args),
            r#"/i "C:\Users\a b\AppData\Local\Heffy\updates\Heffy-windows-x64.msi" /passive /norestart"#
        );
        assert_eq!(quote_arg("plain"), "plain");
        assert_eq!(quote_arg(r#"a "quoted" path\"#), r#""a \"quoted\" path\\""#);
        assert_eq!(win32_error(0x8007_04C7u32 as i32, 0), 1223);
        assert_eq!(win32_error(0x8007_0005u32 as i32, 0), 5);
        assert_eq!(win32_error(0, 1223), 1223);
        assert_eq!(win32_error(0, 0), 1);
    }
}

#[cfg(all(test, windows))]
#[path = "install_tests.rs"]
mod install_tests;

#[cfg(test)]
mod page_tests {
    use crate::contracts::UiAction;

    /// What ui/app.js posts for updates.
    #[test]
    fn the_pages_update_messages_parse() {
        let p = |s: &str| serde_json::from_str::<UiAction>(s).unwrap();
        assert_eq!(
            p(r#"{"type":"check_updates"}"#),
            UiAction::CheckUpdates { injected: true }
        );
        assert_eq!(
            p(r#"{"type":"restart_to_update"}"#),
            UiAction::RestartToUpdate { injected: true }
        );
        assert_eq!(p(r#"{"type":"quit"}"#), UiAction::Quit { injected: true });
        assert_eq!(
            p(r#"{"type":"update_notice","keep":false}"#),
            UiAction::UpdateNotice {
                keep: false,
                injected: true
            }
        );
        assert_eq!(p(r#"{"type":"update_notice_shown"}"#), UiAction::UpdateNoticeShown);
    }
}

/// Strictly newer and both well formed: never a downgrade or the same version again.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((version(candidate), version(current)), (Some(c), Some(v)) if c > v)
}

fn sha_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Deserialize)]
struct RawVerified {
    #[serde(default)]
    signature: bool,
    #[serde(default)]
    sha256: bool,
    #[serde(default)]
    size: bool,
}

/// Which checks the brain's error answer says completed. Only an explicit
/// `verified` object counts; a missing or unreadable answer claims nothing.
fn error_checks(stdout: &str) -> (bool, bool, bool) {
    let Some(line) = stdout.lines().rev().map(str::trim).find(|l| l.starts_with('{')) else {
        return (false, false, false);
    };
    let Ok(raw) = serde_json::from_str::<Raw>(line) else {
        return (false, false, false);
    };
    match raw.verified {
        Some(v) => (v.signature, v.sha256, v.size),
        None => (false, false, false),
    }
}

#[cfg(test)]
mod partial_check_tests {
    use super::*;

    fn record_for(stdout: &str) -> retry::AttemptRecord {
        let mut reports = Vec::new();
        run_update("0.2.5", || Ok(stdout.to_string()), &mut |_| {}, &mut |r| {
            reports.push(r)
        });
        assert_eq!(reports.len(), 1);
        reports.remove(0)
    }

    #[test]
    fn a_failed_update_reports_only_the_checks_that_completed() {
        let size = record_for(
            r#"{"status":"error","error":"The download was larger than the signed manifest says, so it was refused and deleted.","error_class":"size_mismatch","verified":{"signature":true,"sha256":false,"size":false}}"#,
        );
        assert!(!size.ok && size.class == retry::ErrorClass::SizeMismatch);
        assert!(size.verified_signature && !size.verified_sha256 && !size.verified_size);

        let hash = record_for(
            r#"{"status":"error","error":"The download does not match the signed manifest (SHA-256), so it was refused and deleted.","error_class":"hash_mismatch","verified":{"signature":true,"sha256":false,"size":true}}"#,
        );
        assert!(!hash.ok && hash.class == retry::ErrorClass::HashMismatch);
        assert!(hash.verified_signature && !hash.verified_sha256 && hash.verified_size);

        let verify = record_for(
            r#"{"status":"error","error":"The installer does not match the signed manifest, so it was not installed.","error_class":"hash_mismatch","verified":{"signature":true,"sha256":false,"size":true}}"#,
        );
        assert!(verify.verified_signature && !verify.verified_sha256 && verify.verified_size);
    }

    #[test]
    fn a_legacy_error_without_verified_fields_claims_no_checks() {
        let legacy = record_for(
            r#"{"status":"error","error":"The download was larger than the signed manifest says, so it was refused and deleted.","error_class":"size_mismatch"}"#,
        );
        assert!(!legacy.ok && legacy.class == retry::ErrorClass::SizeMismatch);
        assert!(!legacy.verified_signature && !legacy.verified_sha256 && !legacy.verified_size);
    }
}
