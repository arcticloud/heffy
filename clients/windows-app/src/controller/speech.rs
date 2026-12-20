//! The speech models on this PC, the port of macOS `SpeechModel.swift`: the
//! brain's own `speech-model status|install|remove <spec>` command (found
//! the way the brain host finds the brain), one at a time on a worker
//! thread, its output lines turned into [`SpeechMsg`]s for the UI thread.
//!
//! Output (`heffy.cli.cmd_speech_model`): status prints `unavailable`
//! (wrong Python) or `needs-runtime` (no local-stt extra), then
//! `<spec> ready|missing` per model; install prints `progress 0.42` lines,
//! then `ready` or `error <why>`; remove prints `missing` or `error <why>`.
//! Cancel kills the download; the partial `*.part` file is deleted here
//! (the CLI only cleans up on SIGTERM, which Windows has not).

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use super::applog::log;
use super::ports::{Internal, Wake, lock};
use crate::brainhost::Launcher;
use crate::contracts::WAKE_MODEL;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// One model the brain can run on this PC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelInfo {
    pub spec: &'static str,
    pub name: &'static str,
    /// Its folder under the models folder (`local_speech.MODELS[spec].folder`).
    pub folder: &'static str,
    pub size_mb: f64,
    pub note: &'static str,
    /// The languages it hears, in words.
    pub languages: &'static str,
    /// How quickly it writes 5 s of speech on a usual PC (measured with the
    /// brain's 4 threads, REPORT-VOICE.md).
    pub speed: &'static str,
    /// Language codes it is the best choice for: Settings suggests it when
    /// the person picks that language.
    pub best_for: &'static [&'static str],
}

/// The brain's catalog (`src/heffy/audio/local_speech.py`), sizes summed
/// from its file list.
pub const CATALOG: [ModelInfo; 5] = [
    ModelInfo {
        spec: "parakeet:v3",
        name: "Parakeet v3",
        folder: "parakeet-tdt-0.6b-v3-int8",
        size_mb: 670.0,
        note: "Recommended for most languages. Accurate and quick.",
        languages: "25 European languages",
        speed: SPEED_PARAKEET,
        best_for: &[],
    },
    ModelInfo {
        spec: "gigaam:v4",
        name: "GigaAM v4",
        folder: "gigaam-v4-e2e-rnnt-int8",
        size_mb: 249.0,
        note: "The fewest mistakes on Russian in our tests. Writes punctuation.",
        languages: "Russian",
        speed: SPEED_GIGAAM,
        best_for: &["ru"],
    },
    ModelInfo {
        spec: "canary:180m-flash",
        name: "Canary 180M Flash",
        folder: "canary-180m-flash-mix",
        size_mb: 543.0,
        note: "Fastest, but misses more words.",
        languages: "English, French, German or Spanish",
        speed: "Very fast",
        best_for: &[],
    },
    ModelInfo {
        spec: "whisper:small",
        name: "Whisper Small",
        folder: "whisper-small-quantized",
        size_mb: 250.0,
        note: "Smallest. Weak on single words.",
        languages: "99 languages",
        speed: "Fast",
        best_for: &[],
    },
    ModelInfo {
        spec: "whisper:turbo",
        name: "Whisper Turbo",
        folder: "whisper-large-v3-turbo-quantized",
        size_mb: 1086.0,
        note: "Accurate, but slow on most PCs; uses up to 4 GB of memory.",
        languages: "99 languages",
        speed: SPEED_WHISPER_TURBO,
        best_for: &[],
    },
];

// Measured with onnx-asr 0.13 on a 6-core desktop CPU (i5-12400F, 4 threads)
// over 155 Russian clips, December 2026.
const SPEED_PARAKEET: &str = "About 0.8 s for 5 s of speech";
const SPEED_GIGAAM: &str = "About 0.25 s for 5 s of speech";
const SPEED_WHISPER_TURBO: &str = "Slow: about 9 s for 5 s of speech";

pub fn info(spec: &str) -> Option<&'static ModelInfo> {
    CATALOG.iter().find(|m| m.spec == spec)
}

/// The wake word detector's two models (`audio/wake.py` MODELS), fetched by
/// the brain's `wake-model` command under the spec [`WAKE_MODEL`].
pub const WAKE_FOLDERS: [&str; 2] = ["wake-kws-zipformer-zh-en-3m", "wake-zipformer-small-ru"];
pub const WAKE_SIZE_MB: f64 = 61.0;

/// The brain command and arguments for `action` on `spec`.
fn command(action: &'static str, spec: &str) -> Vec<String> {
    if spec == WAKE_MODEL {
        vec!["wake-model".into(), action.into()]
    } else {
        let mut v = vec!["speech-model".to_string(), action.to_string()];
        if !spec.is_empty() {
            v.push(spec.into());
        }
        v
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SpeechReq {
    Status,
    Install(String),
    Remove(String),
    /// Stop the running download.
    Cancel,
    /// `stt-check <spec>`: does this speech-to-text choice work? Runs beside
    /// a download, with only `key` (its env var and value) added to the
    /// helper's keyless environment.
    Check {
        spec: String,
        base_url: String,
        key: Option<(String, crate::contracts::Secret)>,
    },
    /// "Keep it on this PC" (`offline.rs`), on this same worker.
    Offline(super::offline::OfflineReq),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SpeechMsg {
    /// Which models are ready; `problem` when this brain cannot run any.
    Status {
        ready: Vec<String>,
        problem: Option<String>,
    },
    Progress {
        spec: String,
        progress: f64,
    },
    Installed {
        spec: String,
    },
    Removed {
        spec: String,
    },
    Failed {
        spec: String,
        why: String,
    },
    Cancelled {
        spec: String,
    },
    /// The wake word models: on disk, or why this brain cannot listen.
    WakeStatus {
        ready: bool,
        problem: Option<String>,
    },
    /// What `stt-check` said.
    Checked {
        spec: String,
        base_url: String,
        ok: bool,
        message: String,
    },
    /// "Keep it on this PC": a plan, progress or the end of one request.
    Offline(super::offline::OfflineMsg),
}

pub trait SpeechPort {
    fn send(&mut self, req: SpeechReq);
}

/// The line for the user when the status says this brain has no local speech.
pub const UNAVAILABLE: &str =
    "On-device speech is not available in this copy of Heffy. Reinstall Heffy to get it back.";
pub const WAKE_UNAVAILABLE: &str =
    "Listening for the name is not available in this copy of Heffy. Reinstall Heffy to get it back.";
pub const NO_RUNTIME: &str = "On-device speech is not included in this copy of Heffy. Reinstall Heffy to use it.";

/// What one output line of `speech-model` means.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Unavailable,
    NeedsRuntime,
    Model { spec: String, ready: bool },
    Progress(f64),
    Ready,
    Missing,
    Error(String),
}

pub fn parse_line(line: &str) -> Option<Line> {
    let l = line.trim();
    match l {
        "unavailable" => return Some(Line::Unavailable),
        "needs-runtime" => return Some(Line::NeedsRuntime),
        "ready" => return Some(Line::Ready),
        "missing" => return Some(Line::Missing),
        _ => {}
    }
    if let Some(p) = l.strip_prefix("progress ") {
        return p
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|p| p.is_finite())
            .map(|p| Line::Progress(p.clamp(0.0, 1.0)));
    }
    if let Some(why) = l.strip_prefix("error ") {
        return Some(Line::Error(why.trim().to_string()));
    }
    let (spec, state) = l.split_once(' ')?;
    info(spec)?;
    match state {
        "ready" => Some(Line::Model {
            spec: spec.into(),
            ready: true,
        }),
        "missing" => Some(Line::Model {
            spec: spec.into(),
            ready: false,
        }),
        _ => None,
    }
}

/// `~\.heffy\models`: where the brain and the `speech-model` process keep
/// the models (`local_speech.models_root`, `home.py`). Both get no `HEFFY_*`
/// variable (brainhost's allow list), so `HEFFY_MODELS_DIR` is not followed
/// here either: the app cleans the folder they use (S24).
pub fn models_root() -> PathBuf {
    models_root_with(|k| std::env::var_os(k))
}

fn models_root_with(env: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    let home = env("USERPROFILE")
        .or_else(|| env("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join(".heffy").join("models")
}

/// Deletes what a stopped download left (`<file>.<random>.part`).
pub fn remove_partial(spec: &str) -> usize {
    let folders: Vec<&str> = if spec == WAKE_MODEL {
        WAKE_FOLDERS.to_vec()
    } else {
        info(spec).map(|m| vec![m.folder]).unwrap_or_default()
    };
    folders
        .into_iter()
        .filter_map(|f| std::fs::read_dir(models_root().join(f)).ok())
        .flat_map(|dir| dir.flatten())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
        .filter(|e| std::fs::remove_file(e.path()).is_ok())
        .count()
}

/// The real worker: one `speech-model` process at a time.
pub struct SpeechWorker {
    tx: Sender<SpeechReq>,
    running: Arc<Mutex<Option<Child>>>,
    cancelled: Arc<AtomicBool>,
}

impl SpeechWorker {
    pub fn spawn(out: Sender<Internal>, wake: Wake) -> Result<SpeechWorker, String> {
        let (tx, rx) = channel::<SpeechReq>();
        let running: Arc<Mutex<Option<Child>>> = Arc::default();
        let cancelled = Arc::new(AtomicBool::new(false));
        let (run, cancel) = (running.clone(), cancelled.clone());
        std::thread::Builder::new()
            .name("heffy-speech-models".into())
            .spawn(move || {
                let send = |m: SpeechMsg| {
                    if out.send(Internal::Speech(m)).is_ok() {
                        wake();
                    }
                };
                while let Ok(req) = rx.recv() {
                    match req {
                        SpeechReq::Status => {
                            send(status(&run));
                            send(wake_status(&run));
                        }
                        SpeechReq::Install(spec) => {
                            cancel.store(false, Ordering::SeqCst);
                            let m = install(&spec, &run, &cancel, &send);
                            send(m);
                        }
                        SpeechReq::Remove(spec) => send(remove(&spec, &run)),
                        SpeechReq::Offline(r) => {
                            cancel.store(false, Ordering::SeqCst);
                            let m = super::offline::work(r, &run, &cancel, &send);
                            send(SpeechMsg::Offline(m));
                        }
                        SpeechReq::Cancel => {}
                        SpeechReq::Check { spec, base_url, key } => {
                            // Beside a download, on its own thread.
                            let (out, wake) = (out.clone(), wake.clone());
                            let _ = std::thread::Builder::new()
                                .name("heffy-stt-check".into())
                                .spawn(move || {
                                    let m = check(&spec, &base_url, key);
                                    if out.send(Internal::Speech(m)).is_ok() {
                                        wake();
                                    }
                                });
                        }
                    }
                }
            })
            .map_err(|e| format!("Heffy could not start speech models: {e}."))?;
        Ok(SpeechWorker { tx, running, cancelled })
    }
}

impl SpeechPort for SpeechWorker {
    fn send(&mut self, req: SpeechReq) {
        if req == SpeechReq::Cancel {
            // Now, from this thread: the worker is busy reading the download.
            self.cancelled.store(true, Ordering::SeqCst);
            if let Some(c) = lock(&self.running).as_mut() {
                let _ = c.kill();
            }
            return;
        }
        let _ = self.tx.send(req);
    }
}

/// The brain's `speech-model <args>` with no console window, inside a
/// kill-on-close job, its stdout piped. Its environment is the brain's
/// allow list without keys (N7).
fn start(args: &[String]) -> Result<(Child, Option<heffy_windows::brain::Job>), String> {
    start_with(args, speech_env(std::env::vars_os()))
}

fn start_with(
    args: &[String],
    env: Vec<(OsString, OsString)>,
) -> Result<(Child, Option<heffy_windows::brain::Job>), String> {
    let exe = std::env::current_exe().unwrap_or_default();
    let launcher =
        Launcher::find(&exe).ok_or("The brain is missing, so speech models cannot be checked. Reinstall Heffy.")?;
    let mut cmd = Command::new(&launcher.program);
    cmd.args(&launcher.prefix)
        .args(args)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(dir) = launcher.program.parent().filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    let _held = launcher.pin()?;
    heffy_windows::brain::spawn_contained(&mut cmd, CREATE_NO_WINDOW)
        .map_err(|e| format!("Heffy could not run its brain: {e}."))
}

/// The speech process's environment: the brain's allow list without keys
/// or the owner token (N7), so no model key, proxy or `HEFFY_*` setting
/// from outside reaches it (S7h), and Python in UTF-8.
fn speech_env(base: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)> {
    crate::brainhost::helper_env(base, &heffy_windows::win::system_dirs())
}

/// Runs `args`, calling `each` per output line. Returns whether it exited 0.
pub(super) fn run(args: &[String], running: &Mutex<Option<Child>>, mut each: impl FnMut(&str)) -> Result<bool, String> {
    // The job kills the process if the app goes away; it is dropped only
    // after the process has been waited for.
    let (mut child, _job) = start(args)?;
    let stdout = child.stdout.take();
    *lock(running) = Some(child);
    if let Some(out) = stdout {
        for line in BufReader::new(out).lines() {
            match line {
                Ok(l) => each(&l),
                Err(_) => break,
            }
        }
    }
    let child = lock(running).take();
    let ok = match child {
        Some(mut c) => c.wait().map(|s| s.success()).unwrap_or(false),
        None => false,
    };
    Ok(ok)
}

fn status(running: &Mutex<Option<Child>>) -> SpeechMsg {
    let mut ready = Vec::new();
    let mut problem = None;
    let r = run(&command("status", ""), running, |l| match parse_line(l) {
        Some(Line::Unavailable) => problem = Some(UNAVAILABLE.to_string()),
        Some(Line::NeedsRuntime) => problem = Some(NO_RUNTIME.to_string()),
        Some(Line::Model { spec, ready: true }) => ready.push(spec),
        _ => {}
    });
    if let Err(e) = r {
        problem = Some(e);
    }
    log(&format!(
        "speech models: {} ready{}",
        ready.len(),
        if problem.is_some() { ", not available" } else { "" }
    ));
    SpeechMsg::Status { ready, problem }
}

/// `wake-model status`: `ready`, `missing` or `unavailable` (an older
/// brain without the command prints nothing useful: unavailable too).
fn wake_status(running: &Mutex<Option<Child>>) -> SpeechMsg {
    let mut state = None;
    let r = run(&command("status", WAKE_MODEL), running, |l| match l.trim() {
        "ready" => state = Some(true),
        "missing" => state = Some(false),
        _ => {}
    });
    match (r, state) {
        (Ok(_), Some(ready)) => SpeechMsg::WakeStatus { ready, problem: None },
        (Err(e), _) => SpeechMsg::WakeStatus {
            ready: false,
            problem: Some(e),
        },
        (Ok(_), None) => SpeechMsg::WakeStatus {
            ready: false,
            problem: Some(WAKE_UNAVAILABLE.into()),
        },
    }
}

fn install(spec: &str, running: &Mutex<Option<Child>>, cancelled: &AtomicBool, send: &dyn Fn(SpeechMsg)) -> SpeechMsg {
    let mut result: Option<Result<(), String>> = None;
    let mut last = -1.0;
    log(&format!("speech model {spec}: install"));
    let r = run(&command("install", spec), running, |l| match parse_line(l) {
        Some(Line::Progress(p)) if p - last >= 0.01 || p >= 1.0 => {
            last = p;
            send(SpeechMsg::Progress {
                spec: spec.into(),
                progress: p,
            });
        }
        Some(Line::Ready) => result = Some(Ok(())),
        Some(Line::Error(why)) => result = Some(Err(why)),
        _ => {}
    });
    if cancelled.swap(false, Ordering::SeqCst) {
        let n = remove_partial(spec);
        log(&format!("speech model {spec}: cancelled ({n} partial files removed)"));
        return SpeechMsg::Cancelled { spec: spec.into() };
    }
    let msg = match (r, result) {
        (Ok(true), Some(Ok(()))) => SpeechMsg::Installed { spec: spec.into() },
        (Err(e), _) | (_, Some(Err(e))) => SpeechMsg::Failed {
            spec: spec.into(),
            why: e,
        },
        _ => SpeechMsg::Failed {
            spec: spec.into(),
            why: "The download stopped. Try again.".into(),
        },
    };
    log(&format!(
        "speech model {spec}: {}",
        if matches!(msg, SpeechMsg::Installed { .. }) {
            "ready"
        } else {
            "failed"
        }
    ));
    msg
}

/// The longest a key check may take: the brain gives the service 15 s.
const CHECK_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

/// `stt-check` arguments. The spec and the address are checked again here
/// so a stored value can never become another flag; the key never goes on
/// the command line (only into the child's environment).
pub fn check_args(spec: &str, base_url: &str) -> Result<Vec<String>, String> {
    let spec = spec.trim();
    if spec.is_empty() || spec.len() > 200 || spec.starts_with('-') || !spec.chars().all(|c| c.is_ascii_graphic()) {
        return Err("Pick a speech-to-text service first.".into());
    }
    let mut args = vec!["stt-check".to_string(), spec.to_string()];
    if spec.starts_with("custom-stt") {
        args.push("--stt-base-url".into());
        args.push(crate::brainhost::stt_base_url_arg(base_url)?);
    }
    args.push("--app".into());
    Ok(args)
}

/// The check's environment: the helper's (no key, no proxy) plus the one key.
pub fn check_env(
    base: impl IntoIterator<Item = (OsString, OsString)>,
    key: Option<&(String, crate::contracts::Secret)>,
) -> Vec<(OsString, OsString)> {
    let mut env = speech_env(base);
    if let Some((name, value)) =
        key.filter(|(n, v)| crate::contracts::KEY_ENVS.contains(&n.as_str()) && !v.trim().is_empty())
    {
        env.push((name.into(), value.trim().into()));
        env.push(("HEFFY_APP_KEYS".into(), name.into()));
    }
    env
}

/// `ok <words>` / `error <words>` from `stt-check`.
pub fn parse_check(line: &str) -> Option<(bool, String)> {
    let l = line.trim();
    if let Some(m) = l.strip_prefix("ok ") {
        return Some((true, m.trim().to_string()));
    }
    l.strip_prefix("error ").map(|m| (false, m.trim().to_string()))
}

fn check(spec: &str, base_url: &str, key: Option<(String, crate::contracts::Secret)>) -> SpeechMsg {
    let done = |ok: bool, message: String| SpeechMsg::Checked {
        spec: spec.into(),
        base_url: base_url.into(),
        ok,
        message,
    };
    let args = match check_args(spec, base_url) {
        Ok(a) => a,
        Err(e) => return done(false, e),
    };
    log(&format!("stt check: {}", spec));
    let (mut child, _job) = match start_with(&args, check_env(std::env::vars_os(), key.as_ref())) {
        Ok(c) => c,
        Err(e) => return done(false, e),
    };
    let stdout = child.stdout.take();
    let child = Arc::new(Mutex::new(Some(child)));
    let finished = Arc::new(AtomicBool::new(false));
    let (c2, f2) = (child.clone(), finished.clone());
    let _ = std::thread::Builder::new()
        .name("heffy-stt-check-wait".into())
        .spawn(move || {
            let start = std::time::Instant::now();
            while start.elapsed() < CHECK_WAIT {
                if f2.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            if let Some(c) = lock(&c2).as_mut() {
                let _ = c.kill();
            }
        });
    let mut result = None;
    if let Some(out) = stdout {
        for line in BufReader::new(out).lines() {
            match line {
                Ok(l) => {
                    if result.is_none() {
                        result = parse_check(&l);
                    }
                }
                Err(_) => break,
            }
        }
    }
    finished.store(true, Ordering::SeqCst);
    if let Some(mut c) = lock(&child).take() {
        let _ = c.wait();
    }
    let (ok, message) = result.unwrap_or((
        false,
        "The check did not finish. Check your internet connection and try again.".into(),
    ));
    log(&format!("stt check: {}", if ok { "ok" } else { "failed" }));
    done(ok, message)
}

fn remove(spec: &str, running: &Mutex<Option<Child>>) -> SpeechMsg {
    let mut why = None;
    log(&format!("speech model {spec}: remove"));
    let r = run(&command("remove", spec), running, |l| {
        if let Some(Line::Error(e)) = parse_line(l) {
            why = Some(e);
        }
    });
    match (r, why) {
        (Ok(true), None) => SpeechMsg::Removed { spec: spec.into() },
        (Err(e), _) | (_, Some(e)) => SpeechMsg::Failed {
            spec: spec.into(),
            why: e,
        },
        (Ok(false), None) => SpeechMsg::Failed {
            spec: spec.into(),
            why: "Could not remove the model. Close Heffy and try again.".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S7h: the speech process gets the brain's cleaned environment: no
    /// model key and no `HEFFY_*` setting from outside.
    #[test]
    fn the_speech_process_gets_a_cleaned_environment() {
        let base = vec![
            ("PATH".into(), "C:\\Windows".into()),
            ("HTTPS_PROXY".into(), "http://proxy:8080".into()),
            ("http_proxy".into(), "http://proxy:8080".into()),
            ("All_Proxy".into(), "http://proxy:8080".into()),
            ("NO_PROXY".into(), "*".into()),
            ("OPENAI_API_KEY".into(), "sk-x".into()),
            ("heffy_brain_url".into(), "ws://evil".into()),
            ("HEFFY_OWNER_TOKEN".into(), "t".into()),
            ("PYTHONUTF8".into(), "0".into()),
        ];
        let env = speech_env(base.clone());
        let names: Vec<String> = env.iter().map(|(k, _)| k.to_string_lossy().to_uppercase()).collect();
        for gone in [
            "HTTPS_PROXY",
            "HTTP_PROXY",
            "ALL_PROXY",
            "NO_PROXY",
            "OPENAI_API_KEY",
            "HEFFY_BRAIN_URL",
            "HEFFY_OWNER_TOKEN",
        ] {
            assert!(!names.iter().any(|n| n == gone), "{gone} in {names:?}");
        }
        assert!(env.iter().any(|(k, v)| k == "PYTHONUTF8" && v == "1"));
        assert!(names.iter().any(|n| n == "PATH"));
        // N7: it is the brain's allow list without keys, nothing of its own.
        assert_eq!(
            env,
            crate::brainhost::helper_env(base, &heffy_windows::win::system_dirs())
        );
    }

    /// S24: the app, the model-install process and the brain agree on the
    /// models folder. Both children get no `HEFFY_*` variable, so the
    /// app's own cleanup must not follow `HEFFY_MODELS_DIR` either: it is
    /// always the profile's `.heffy\models`, as for them.
    #[test]
    fn the_models_folder_is_the_one_the_children_use() {
        let env = |k: &str| match k {
            "HEFFY_MODELS_DIR" => Some(OsString::from("C:\\elsewhere")),
            "USERPROFILE" => Some(OsString::from("C:\\Users\\me")),
            _ => None,
        };
        assert_eq!(
            models_root_with(env),
            PathBuf::from("C:\\Users\\me").join(".heffy").join("models")
        );
        let child = speech_env(vec![
            ("HEFFY_MODELS_DIR".into(), "C:\\elsewhere".into()),
            ("USERPROFILE".into(), "C:\\Users\\me".into()),
        ]);
        assert!(!child.iter().any(|(k, _)| k == "HEFFY_MODELS_DIR"));
        assert!(child.iter().any(|(k, v)| k == "USERPROFILE" && v == "C:\\Users\\me"));
        let brain = crate::brainhost::child_env(
            vec![("HEFFY_MODELS_DIR".into(), "C:\\elsewhere".into())],
            &[],
            "t",
            &heffy_windows::win::system_dirs(),
        );
        assert!(!brain.iter().any(|(k, _)| k == "HEFFY_MODELS_DIR"));
    }

    #[test]
    fn output_lines_are_read_like_macos() {
        assert_eq!(parse_line("unavailable"), Some(Line::Unavailable));
        assert_eq!(parse_line("needs-runtime"), Some(Line::NeedsRuntime));
        assert_eq!(
            parse_line("parakeet:v3 ready"),
            Some(Line::Model {
                spec: "parakeet:v3".into(),
                ready: true
            })
        );
        assert_eq!(
            parse_line("whisper:small missing\r"),
            Some(Line::Model {
                spec: "whisper:small".into(),
                ready: false
            })
        );
        assert_eq!(parse_line("progress 0.42"), Some(Line::Progress(0.42)));
        assert_eq!(parse_line("progress 7"), Some(Line::Progress(1.0)));
        assert_eq!(parse_line("progress nan"), None);
        assert_eq!(parse_line("ready"), Some(Line::Ready));
        assert_eq!(
            parse_line("error Download failed (ConnectError)."),
            Some(Line::Error("Download failed (ConnectError).".into()))
        );
        assert_eq!(parse_line("other:x ready"), None);
        assert_eq!(parse_line("hello"), None);
    }

    #[test]
    fn the_catalog_matches_the_brain() {
        let specs: Vec<_> = CATALOG.iter().map(|m| m.spec).collect();
        assert_eq!(
            specs,
            [
                "parakeet:v3",
                "gigaam:v4",
                "canary:180m-flash",
                "whisper:small",
                "whisper:turbo"
            ]
        );
        assert!(info("whisper:small").is_some_and(|m| m.size_mb < 600.0));
        // Exactly one model is suggested for Russian: the measured winner.
        let ru: Vec<_> = CATALOG
            .iter()
            .filter(|m| m.best_for.contains(&"ru"))
            .map(|m| m.spec)
            .collect();
        assert_eq!(ru, ["gigaam:v4"]);
        assert!(CATALOG.iter().all(|m| !m.languages.is_empty() && !m.speed.is_empty()));
        assert_eq!(
            parse_line("gigaam:v4 ready"),
            Some(Line::Model {
                spec: "gigaam:v4".into(),
                ready: true
            })
        );
    }

    /// The key check: the key only in the child's environment, never in its
    /// arguments; a spec or address that could become a flag is refused.
    #[test]
    fn the_key_check_keeps_the_key_off_the_command_line() {
        let args = check_args("groq:whisper-large-v3-turbo", "").unwrap();
        assert_eq!(args, ["stt-check", "groq:whisper-large-v3-turbo", "--app"]);
        let args = check_args("custom-stt:whisper-1", "https://stt.example.com/v1").unwrap();
        assert_eq!(
            args,
            [
                "stt-check",
                "custom-stt:whisper-1",
                "--stt-base-url",
                "https://stt.example.com/v1",
                "--app"
            ]
        );
        assert!(check_args("--provider=x", "").is_err());
        assert!(check_args("", "").is_err());
        assert!(check_args("custom-stt:x", "").is_err());
        assert!(
            check_args("custom-stt:x", "http://stt.example.com/v1").is_err(),
            "plain http only on this PC"
        );
        assert!(check_args("custom-stt:x", "https://me:pw@stt.example.com").is_err());
        assert!(check_args("custom-stt:x", "http://127.0.0.1:9000/v1").is_ok());

        let base = vec![
            ("PATH".into(), "C:\\Windows".into()),
            ("GROQ_API_KEY".into(), "gsk-from-outside".into()),
            ("OPENAI_API_KEY".into(), "sk-x".into()),
        ];
        let key = ("GROQ_API_KEY".to_string(), crate::contracts::Secret::from("gsk-saved"));
        let env = check_env(base.clone(), Some(&key));
        let vals: Vec<_> = env
            .iter()
            .filter(|(k, _)| k.to_string_lossy().ends_with("_API_KEY"))
            .collect();
        assert_eq!(
            vals,
            [&(OsString::from("GROQ_API_KEY"), OsString::from("gsk-saved"))],
            "only the saved key, nothing from outside"
        );
        let unknown = ("SOMETHING_ELSE".to_string(), crate::contracts::Secret::from("x"));
        assert!(
            !check_env(base, Some(&unknown))
                .iter()
                .any(|(k, _)| k == "SOMETHING_ELSE")
        );
        assert_eq!(
            parse_check("ok Connected. Groq accepted the key."),
            Some((true, "Connected. Groq accepted the key.".into()))
        );
        assert_eq!(
            parse_check("error Groq refused the key (HTTP 401)."),
            Some((false, "Groq refused the key (HTTP 401).".into()))
        );
        assert_eq!(parse_check("note something"), None);
    }
}
