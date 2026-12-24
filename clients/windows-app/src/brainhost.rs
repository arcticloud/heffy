//! Starts and keeps the brain: the bundled one next to the app, or
//! `heffy` from PATH in a dev checkout. Keys from Credential Manager go in
//! its environment only; an owner token proves the brain is ours. Work
//! package C (with `clients/windows/src/brain.rs`).
//!
//! The port of macOS `BrainProcess` + `BrainLaunch`:
//!
//! - command: `<python> -I -B -u -X utf8 -m heffy.cli serve --host
//!   127.0.0.1 --port P --provider .. --decider .. [--stt ..]
//!   [--stt-language ..]` for the bundled Python (`brain\python\python.exe`
//!   in the install), or `heffy serve ...` / `HEFFY_BRAIN_CMD` in a dev
//!   checkout;
//! - environment: the app's own, without inherited model keys (`*_API_KEY`)
//!   or `HEFFY_*` settings, plus the keys the app hands it, the key names
//!   (`HEFFY_APP_KEYS`, never values), a fresh owner token
//!   (`HEFFY_OWNER_TOKEN`), `HEFFY_EXIT_WITH_APP=1` (the brain exits
//!   when its stdin closes), `PYTHONUNBUFFERED=1`, `PYTHONUTF8=1`;
//! - no console window; stdout and stderr go to
//!   `%LOCALAPPDATA%\Heffy\logs\brain.log` (key values scrubbed, rotated
//!   at 5 MB to `brain.1.log`);
//! - a kill-on-close job object, so a crashed app never leaves a brain behind;
//! - a listener the app did not start is never used as the app's brain;
//!   when one holds the port in `brain_url`, ours runs on another free
//!   loopback port for this run ([`BrainHost::url`], [`moved_line`]), and
//!   only when [`MOVE_TRIES`] ports in a row are taken too is the result
//!   [`BrainState::Foreign`]; a change of model, speech or keys restarts
//!   ours (an in-memory fingerprint, never logged).
#![allow(dead_code)]

use crate::contracts::{BrainState, BrainView, Settings};
use crate::keys::KeyStore;
use crate::owner::{OwnerAuth, new_token};
use heffy_windows::brain::{Job, Listener, listeners, listening, process_name, spawn_contained};
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::hash::{BuildHasher, RandomState};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a brain may take to listen (the first start after install can be
/// slow while Defender scans the Python files).
pub const START_WAIT: Duration = Duration::from_secs(60);
/// `brain.log` is moved to `brain.1.log` past this size.
pub const LOG_ROTATE_BYTES: u64 = 5 * 1024 * 1024;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;
const KEEP_LINES: usize = 200;
const KEEP_NOTES: usize = 50;
/// Spoken-to-text on this computer when the user picked local voice but no model.
pub const DEFAULT_SPEECH_MODEL: &str = "parakeet:v3";

/// How to run the brain: `program prefix... serve --host ...`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launcher {
    pub program: PathBuf,
    /// Arguments before `serve` (`-I -B -u -X utf8 -m heffy.cli` for a Python).
    pub prefix: Vec<String>,
    /// The brain shipped with the app (its errors say "reinstall").
    pub bundled: bool,
}

impl Launcher {
    /// Keep these handles alive through the call that creates the child.
    pub fn pin(&self) -> Result<Vec<File>, String> {
        #[cfg(windows)]
        if !heffy_windows::brain::dev_run() {
            return heffy_windows::trust::pin_program(&self.program, self.bundled);
        }
        Ok(Vec::new())
    }

    /// The install's own Python: isolated (-I: no user site-packages,
    /// PYTHONPATH or current folder), no bytecode writes (-B), unbuffered
    /// (-u: -I ignores PYTHONUNBUFFERED), UTF-8 I/O (-X utf8: -I ignores
    /// PYTHONUTF8).
    pub fn bundled(python: PathBuf) -> Self {
        Launcher {
            program: python,
            prefix: strings(&["-I", "-B", "-u", "-X", "utf8", "-m", "heffy.cli"]),
            bundled: true,
        }
    }

    /// A developer's Python (a venv with `pip install -e .`): not isolated,
    /// so PYTHONPATH can point it at a checkout.
    pub fn dev_python(python: PathBuf) -> Self {
        Launcher {
            program: python,
            prefix: strings(&["-B", "-u", "-X", "utf8", "-m", "heffy.cli"]),
            bundled: false,
        }
    }

    /// The `heffy` console script (or any program taking `serve ...`).
    pub fn cli(program: PathBuf) -> Self {
        Launcher {
            program,
            prefix: Vec::new(),
            bundled: false,
        }
    }

    /// `HEFFY_BRAIN_CMD` (a Python or a `heffy` program) when
    /// `HEFFY_DEV=1` in a debug build, then the bundled Python next to `exe`
    /// (`<install>\bin\heffy.exe` -> `<install>\brain\python\python.exe`),
    /// then `heffy.exe` on PATH (absolute entries only). Only what nobody
    /// but this user and the system can change ([`Launcher::search`], S3).
    pub fn find(exe: &Path) -> Option<Launcher> {
        Self::find_checked(exe).ok()
    }

    /// [`find`](Self::find), with why nothing usable was found.
    pub fn find_checked(exe: &Path) -> Result<Launcher, String> {
        if let Some(cmd) = dev_brain_cmd(
            cfg!(debug_assertions),
            std::env::var_os("HEFFY_DEV"),
            std::env::var_os("HEFFY_BRAIN_CMD"),
        ) {
            return Ok(Self::from_path(cmd));
        }
        Self::search(
            exe,
            heffy_windows::brain::dev_run(),
            &heffy_windows::trust::only_trusted_can_write,
            std::env::var_os("PATH").as_deref(),
        )
    }

    /// The bundled brain from an install's trusted layout
    /// ([`heffy_windows::brain::trusted_bundled_python`]): a brain that is
    /// there but that others can change is refused, never passed over.
    /// Then `heffy.exe` in the first absolute PATH folder where both the
    /// folder and the file pass `trusted`. `dev` (a debug build with
    /// `HEFFY_DEV=1`): no checks, and `brain\` beside the exe counts too.
    fn search(
        exe: &Path,
        dev: bool,
        trusted: &dyn Fn(&Path) -> bool,
        path: Option<&OsStr>,
    ) -> Result<Launcher, String> {
        if let Some(python) = heffy_windows::brain::trusted_bundled_python(exe, dev, trusted)? {
            return Ok(Self::bundled(python));
        }
        if dev
            && let Some(python) = exe.parent().map(|d| d.join("brain").join("python").join("python.exe"))
            && python.is_file()
        {
            return Ok(Self::bundled(python));
        }
        let pass = |p: &Path| dev || trusted(p);
        path.and_then(|p| find_in(p, "heffy.exe", &pass))
            .map(Self::cli)
            .ok_or_else(|| MISSING_BRAIN.to_string())
    }

    /// The brain of the install at `exe` and nothing else: the bundled
    /// Python from the install's own layout, trusted ([`Launcher::search`]'s
    /// rules), in every build. No `HEFFY_BRAIN_CMD`, no `brain\` beside a
    /// developer's exe, no `heffy.exe` from PATH. What decides whether an
    /// update may be installed asks only this one (R1-1).
    pub fn installed(exe: &Path, trusted: &dyn Fn(&Path) -> bool) -> Result<Launcher, String> {
        match heffy_windows::brain::trusted_bundled_python(exe, false, trusted)? {
            Some(python) => Ok(Self::bundled(python)),
            None => Err(MISSING_BRAIN.to_string()),
        }
    }

    fn from_path(path: PathBuf) -> Launcher {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let name = name.rsplit(['\\', '/']).next().unwrap_or_default().to_string();
        if name.starts_with("python") {
            Self::dev_python(path)
        } else {
            Self::cli(path)
        }
    }
}

fn strings(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| (*s).to_string()).collect()
}

/// `HEFFY_BRAIN_CMD` gets the brain's keys, so it counts only in a dev
/// setup: a debug build (`debug`, `cfg!(debug_assertions)`) with
/// `HEFFY_DEV=1`. Any program the user's environment names would
/// otherwise run with them, and both variables come from the same
/// environment (S4a). Ignored otherwise, with a log line.
fn dev_brain_cmd(debug: bool, dev: Option<OsString>, cmd: Option<OsString>) -> Option<PathBuf> {
    let cmd = cmd.filter(|v| !v.is_empty())?;
    if debug && dev.as_deref() == Some(OsStr::new("1")) {
        return Some(PathBuf::from(cmd));
    }
    crate::controller::applog::log(if debug {
        "HEFFY_BRAIN_CMD is ignored: set HEFFY_DEV=1 to run a brain of your own"
    } else {
        "HEFFY_BRAIN_CMD is ignored: a release build runs only its own brain"
    });
    None
}

/// What the panel says when no brain can be used.
const MISSING_BRAIN: &str = "Heffy's program files are missing from this install. Reinstall Heffy (or, in a source checkout, run pip install -e . in a virtual environment that is on PATH).";

/// The first `dir\name` in a PATH value whose folder and file pass
/// `trusted` (S3: a folder another user can write may hold anything).
/// Empty and relative entries (`a;;b`, `.`, `bin`) are skipped: they mean
/// the current folder, which may be Downloads.
fn find_in(path: &OsStr, name: &str, trusted: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|d| {
            #[cfg(windows)]
            return heffy_windows::trust::local_path(d);
            #[cfg(not(windows))]
            d.is_absolute()
        })
        .map(|d| d.join(name))
        .find(|p| p.is_file() && p.parent().is_some_and(trusted) && trusted(p))
}

/// `%LOCALAPPDATA%\Heffy\logs\brain.log`.
pub fn default_log_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Heffy")
        .join("logs")
        .join("brain.log")
}

pub struct BrainHost {
    exe: PathBuf,
    log_path: PathBuf,
    start_wait: Duration,
    launcher: Option<Launcher>,
    base_env: Option<Vec<(OsString, OsString)>>,
    /// Who listens on a port ([`listeners`]; a test swaps it).
    listeners: fn(SocketAddr) -> std::io::Result<Vec<Listener>>,
    /// Seeds the config fingerprint; per process, never persisted.
    seed: RandomState,
    running: Option<Running>,
    /// Who held the brain's port when the last `ensure` gave up on it.
    held_by: Option<String>,
}

struct Running {
    child: Child,
    _job: Option<Job>,
    stdin: Option<ChildStdin>,
    /// Where it listens this run: `preferred`, or another free loopback port
    /// when a program that is not our brain held that one.
    addr: SocketAddr,
    /// The port in `brain_url` (Settings; never changed by a move).
    preferred: SocketAddr,
    /// Why it runs on `addr` and not `preferred`, for Settings > Models.
    moved: Option<String>,
    fingerprint: u64,
    token: String,
    bundled: bool,
    log: Arc<Mutex<LogSink>>,
    readers: Vec<JoinHandle<()>>,
}

impl Default for BrainHost {
    fn default() -> Self {
        Self::new()
    }
}

impl BrainHost {
    pub fn new() -> Self {
        BrainHost {
            exe: std::env::current_exe().unwrap_or_default(),
            log_path: default_log_path(),
            start_wait: START_WAIT,
            launcher: None,
            base_env: None,
            listeners,
            seed: RandomState::new(),
            running: None,
            held_by: None,
        }
    }

    /// Run this instead of searching for the brain (tests, a dev override).
    pub fn with_launcher(mut self, launcher: Launcher) -> Self {
        self.launcher = Some(launcher);
        self
    }

    pub fn with_log_path(mut self, path: PathBuf) -> Self {
        self.log_path = path;
        self
    }

    pub fn with_start_wait(mut self, wait: Duration) -> Self {
        self.start_wait = wait;
        self
    }

    #[cfg(test)]
    fn with_listeners(mut self, f: fn(SocketAddr) -> std::io::Result<Vec<Listener>>) -> Self {
        self.listeners = f;
        self
    }

    /// The environment the child's is made from (default: this process's).
    pub fn with_base_env(mut self, env: Vec<(OsString, OsString)>) -> Self {
        self.base_env = Some(env);
        self
    }

    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    /// Starts the brain for these settings and keys unless ours already runs
    /// with the same ones; restarts it when they changed. Blocks up to
    /// [`START_WAIT`] while a brain starts: call it off the UI thread.
    pub fn ensure(&mut self, s: &Settings, keys: &[(String, String)]) -> BrainView {
        self.ensure_with_progress(s, keys, &mut |_| {})
    }

    /// [`ensure`](Self::ensure), calling `progress` about once a second
    /// with a `Starting` view while the brain starts.
    pub fn ensure_with_progress(
        &mut self,
        s: &Settings,
        keys: &[(String, String)],
        progress: &mut dyn FnMut(&BrainView),
    ) -> BrainView {
        let addr = match heffy_client_core::transport::loopback_addr(s.brain_url.trim()) {
            Ok(a) => a,
            Err(e) => {
                self.stop();
                return failed(format!(
                    "The address in Settings does not work ({e}). Use ws://127.0.0.1:8765/v1/session."
                ));
            }
        };
        let place = format!("{}:{}", addr.ip(), addr.port());
        self.held_by = None;

        if !s.auto_start_brain {
            self.stop();
            if on_this_pc(&s.provider) {
                // The promise of this choice (nothing leaves this PC) holds
                // only for the brain Heffy starts: it checks the model's
                // files, and a brain the user started may run a cloud model.
                return failed(
                    "Heffy runs a model on this PC only in the copy Heffy starts itself. Turn on Start the brain automatically in Settings > Models, or pick another model."
                        .into(),
                );
            }
            return if listening(addr) {
                BrainView {
                    state: BrainState::Ready,
                    detail: None,
                }
            } else {
                failed(format!(
                    "Heffy is not running at {place}. Start Heffy, or turn on Start the brain automatically in Settings > Models."
                ))
            };
        }

        let keys = usable_keys(keys);
        let found = match self.launcher.clone() {
            Some(l) => Ok(l),
            None => Launcher::find_checked(&self.exe),
        };
        let launcher = match found {
            Ok(l) => l,
            Err(why) => {
                self.stop();
                return failed(why);
            }
        };
        let args = match serve_args(s, addr) {
            Ok(a) => a,
            Err(e) => {
                self.stop();
                return failed(e);
            }
        };
        let fingerprint = self.fingerprint(&launcher, &args, &keys);

        // Ours, still alive, same config: keep it (on the port it got).
        let ours_listens = self
            .running
            .as_ref()
            .is_some_and(|r| self.ours_listening(r.addr) == Listen::Ours);
        if let Some(r) = &mut self.running {
            let alive = matches!(r.child.try_wait(), Ok(None));
            if alive && r.fingerprint == fingerprint && r.preferred == addr && ours_listens {
                return BrainView {
                    state: BrainState::Ready,
                    detail: r.moved.clone(),
                };
            }
        }
        // Changed, dead or not answering: stop ours before anything else.
        self.stop();

        if let Some(line) = missing_key_line(&s.provider, &keys) {
            return failed(line);
        }
        // A program that is not our brain holds the port (another project's
        // server, another Heffy's brain): ours runs on another free loopback
        // port for this run. It is still the process this host starts and
        // proves (owner token, process, loopback); the other program never
        // gets a byte. A program that takes the new port before ours
        // listens there moves it once more, up to MOVE_TRIES ports.
        let mut at = addr;
        let mut moved = None;
        let mut last = None;
        for _ in 0..=MOVE_TRIES {
            if listening(at) {
                let next = match free_port_beside(at) {
                    Ok(n) => n,
                    Err(e) => {
                        last = Some(BrainView {
                            state: BrainState::Foreign,
                            detail: Some(self.foreign_detail(at)),
                        });
                        crate::controller::applog::log(&format!("brain: no free port to move to ({e})"));
                        break;
                    }
                };
                let line = moved_line(addr.port(), self.holder(addr).as_deref(), next.port());
                crate::controller::applog::log(&line);
                moved = Some(line);
                at = next;
                continue;
            }
            let args = match serve_args(s, at) {
                Ok(a) => a,
                Err(e) => return failed(e),
            };
            let view = self.start(
                launcher.clone(),
                args,
                keys.clone(),
                at,
                addr,
                moved.clone(),
                fingerprint,
                progress,
            );
            if view.state != BrainState::Foreign {
                return view;
            }
            // Taken while ours loaded: another port.
            last = Some(view);
            let next = match free_port_beside(at) {
                Ok(n) => n,
                Err(_) => break,
            };
            let line = moved_line(addr.port(), self.holder(addr).as_deref(), next.port());
            crate::controller::applog::log(&line);
            moved = Some(line);
            at = next;
        }
        self.held_by = self.holder(addr).or_else(|| self.holder(at));
        last.unwrap_or_else(|| BrainView {
            state: BrainState::Foreign,
            detail: Some(self.foreign_detail(addr)),
        })
    }

    /// The program that held the brain's port when the last start gave up
    /// on it ("python.exe"), for the panel's reason.
    pub fn held_by(&self) -> Option<String> {
        self.held_by.clone()
    }

    /// The name of a program listening at `addr` ("python.exe"), or its
    /// process number, when the TCP table says.
    fn holder(&self, addr: SocketAddr) -> Option<String> {
        let l = (self.listeners)(addr).ok()?;
        let pid = l.first()?.pid;
        Some(process_name(pid).unwrap_or_else(|| format!("process {pid}")))
    }

    /// The address the brain this host started listens on this run, as a
    /// session URL (`ws://127.0.0.1:N/v1/session`); None when none runs.
    pub fn url(&self) -> Option<String> {
        self.running.as_ref().map(|r| session_url(r.addr))
    }

    /// Why ours runs on another port than the one in Settings, if it does.
    pub fn moved(&self) -> Option<String> {
        self.running.as_ref().and_then(|r| r.moved.clone())
    }

    /// Who listens at `addr` ([`judge`]), our brain being the child this host
    /// started or a process in its job. A local program that takes the port
    /// while our brain loads never gets `session.create`.
    fn ours_listening(&self, addr: SocketAddr) -> Listen {
        let Some(r) = self.running.as_ref() else {
            return Listen::Nobody;
        };
        let child = r.child.id();
        judge((self.listeners)(addr), &|p| {
            p == child || r._job.as_ref().is_some_and(|j| j.contains(p))
        })
    }

    /// The Foreign line for whoever holds `addr` now (no brain of ours runs).
    fn foreign_detail(&self, addr: SocketAddr) -> String {
        match judge((self.listeners)(addr), &|_| false) {
            Listen::OtherOnAllAddresses(pid) => wildcard_line(addr.port(), pid, process_name(pid).as_deref()),
            _ => foreign_line(addr.port()),
        }
    }

    fn fingerprint(&self, launcher: &Launcher, args: &[String], keys: &[(String, String)]) -> u64 {
        let mut sorted: Vec<_> = keys.iter().collect();
        sorted.sort();
        self.seed.hash_one((&launcher.program, &launcher.prefix, args, sorted))
    }

    #[allow(clippy::too_many_arguments)]
    fn start(
        &mut self,
        launcher: Launcher,
        args: Vec<String>,
        keys: Vec<(String, String)>,
        addr: SocketAddr,
        preferred: SocketAddr,
        moved: Option<String>,
        fingerprint: u64,
        progress: &mut dyn FnMut(&BrainView),
    ) -> BrainView {
        let token = match new_token() {
            Ok(t) => t,
            Err(e) => return failed(format!("Could not make Heffy's owner token: {e}")),
        };
        let mut secrets: Vec<String> = keys.iter().map(|(_, v)| v.clone()).collect();
        secrets.push(token.clone());
        let log = Arc::new(Mutex::new(LogSink::open(&self.log_path, secrets)));
        {
            let mut l = lock(&log);
            let names: Vec<&str> = keys.iter().map(|(k, _)| k.as_str()).collect();
            l.line(&format!(
                "--- heffy starts the brain: {} {} {} (keys: {})",
                launcher.program.display(),
                launcher.prefix.join(" "),
                args.join(" "),
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            ));
        }

        let base: Vec<(OsString, OsString)> = match &self.base_env {
            Some(env) => env.clone(),
            None => std::env::vars_os().collect(),
        };
        let mut cmd = Command::new(&launcher.program);
        cmd.args(&launcher.prefix)
            .args(&args)
            .env_clear()
            .envs(child_env(base, &keys, &token, &heffy_windows::win::system_dirs()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = launcher.program.parent().filter(|d| d.is_dir()) {
            cmd.current_dir(dir);
        }
        let held = if cfg!(test) && self.launcher.is_some() {
            Vec::new() // injected stand-in
        } else {
            match launcher.pin() {
                Ok(files) => files,
                Err(why) => return failed(why),
            }
        };
        // The brain hears the person: its turn on a busy processor comes as early as the app's
        // (`platform::raise_priority`), and Windows does not hand that class down by itself.
        let (mut child, job) = match spawn_contained(&mut cmd, CREATE_NO_WINDOW | ABOVE_NORMAL_PRIORITY_CLASS) {
            Ok(c) => c,
            Err(e) => {
                lock(&log).line(&format!("--- could not start: {e}"));
                return failed(format!("Could not start Heffy ({}): {e}", launcher.program.display()));
            }
        };
        drop(held);
        // The agent never clicks, types into or opens the brain's windows,
        // wherever its Python lives (H1).
        heffy_windows::win::probe::protect(child.id());
        let mut readers = Vec::new();
        if let Some(out) = child.stdout.take() {
            readers.push(pump(out, log.clone()));
        }
        if let Some(err) = child.stderr.take() {
            readers.push(pump(err, log.clone()));
        }
        let stdin = child.stdin.take();
        self.running = Some(Running {
            child,
            _job: job,
            stdin,
            addr,
            preferred,
            moved: moved.clone(),
            fingerprint,
            token,
            bundled: launcher.bundled,
            log,
            readers,
        });

        let started = Instant::now();
        let mut last_report = 0;
        let mut unchecked: Option<String> = None;
        progress(&starting(0));
        loop {
            let r = self.running.as_mut().expect("just started");
            if let Ok(Some(status)) = r.child.try_wait() {
                let view = self.explain_exit(status.code().unwrap_or(-1));
                self.stop();
                return view;
            }
            let foreign = match self.ours_listening(addr) {
                Listen::Ours => {
                    let r = self.running.as_mut().expect("just started");
                    lock(&r.log).line(&format!("--- the brain listens on port {}", addr.port()));
                    return BrainView {
                        state: BrainState::Ready,
                        detail: moved,
                    };
                }
                Listen::Other => Some(foreign_line(addr.port())),
                Listen::OtherOnAllAddresses(pid) => Some(wildcard_line(addr.port(), pid, process_name(pid).as_deref())),
                // S7e: an unreadable table is not proof the port is ours;
                // keep looking until the start deadline.
                Listen::Unknown(e) => {
                    if unchecked.is_none() {
                        let r = self.running.as_mut().expect("just started");
                        lock(&r.log).line(&format!("--- could not read the TCP table ({e}); waiting"));
                    }
                    unchecked = Some(e);
                    None
                }
                Listen::Nobody => None,
            };
            if let Some(line) = foreign {
                let r = self.running.as_mut().expect("just started");
                lock(&r.log).line("--- another program took the port; stopped");
                self.stop();
                return BrainView {
                    state: BrainState::Foreign,
                    detail: Some(line),
                };
            }
            let r = self.running.as_mut().expect("just started");
            let secs = started.elapsed().as_secs();
            if secs >= self.start_wait.as_secs().max(1) {
                let line = match &unchecked {
                    Some(e) => format!(
                        "Heffy could not check which program listens on port {} ({e}), so it stopped Heffy rather than send it your screen. Details: {}",
                        addr.port(),
                        self.log_path.display()
                    ),
                    None => format!(
                        "Heffy did not start within {} s, so it was stopped. Details: {}",
                        self.start_wait.as_secs(),
                        self.log_path.display()
                    ),
                };
                lock(&r.log).line("--- did not listen in time; stopped");
                self.stop();
                return failed(line);
            }
            if secs > last_report {
                last_report = secs;
                progress(&starting(secs));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn explain_exit(&mut self, code: i32) -> BrainView {
        // The crash report's local folder follows the brain log:
        // `<local>\logs\brain.log` belongs to `<local>`; tests give a temp file.
        let crash_dir = match self.log_path.parent() {
            Some(p) if p.file_name().and_then(|n| n.to_str()) == Some("logs") => p.parent().unwrap_or(p).to_path_buf(),
            Some(p) => p.to_path_buf(),
            None => std::env::temp_dir(),
        };
        let Some(r) = &mut self.running else {
            return failed("Heffy stopped.".into());
        };
        // Let the readers drain what the brain printed before it exited.
        let deadline = Instant::now() + Duration::from_secs(2);
        while r.readers.iter().any(|h| !h.is_finished()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut l = lock(&r.log);
        l.line(&format!("--- the brain exited (code {code})"));
        let tail = l.tail_text();
        drop(l);
        // 026-L8-crash-client: a brain exit with an error is a crash to record.
        // Only the exit code becomes an error code and one frame; the brain's
        // output tail is never put into a report.
        if code != 0 {
            crate::crash_report::record_brain_exit(&crash_dir, code);
        }
        home_failure(code, &tail).unwrap_or_else(|| failed(explain(&tail, r.addr.port(), r.bundled, &self.log_path)))
    }

    /// A fresh nonce and proofs for one `session.create` to the brain this
    /// host started; None when it did not start the one running (or none),
    /// or when its port is held by anyone else right now (S5). The driver
    /// asks on every (re)connect, after its socket is open, so a program that
    /// took the port while the brain was away never gets a proof.
    pub fn owner_for(&self, endpoints: Option<(SocketAddr, SocketAddr)>) -> Option<OwnerAuth> {
        let (client, server) = endpoints?;
        let r = self.running.as_ref()?;
        if server != r.addr
            || !heffy_windows::brain::connection_is_ours(client, server, &|pid| {
                pid == r.child.id() || r._job.as_ref().is_some_and(|job| job.contains(pid))
            })
        {
            return None;
        }
        self.owner()
    }

    fn owner(&self) -> Option<OwnerAuth> {
        let r = self.running.as_ref()?;
        if self.ours_listening(r.addr) != Listen::Ours {
            lock(&r.log).line("--- the brain's port is not held by our brain alone: no owner proof sent");
            return None;
        }
        OwnerAuth::new(&r.token).ok()
    }

    /// Whether the brain at the settings' URL is one this host started.
    pub fn is_ours(&self) -> bool {
        self.running.is_some()
    }

    pub fn pid(&self) -> Option<u32> {
        self.running.as_ref().map(|r| r.child.id())
    }

    /// The brain's `note:` lines from this run (a missing key, the checker it
    /// fell back to), for the panel.
    pub fn notes(&self) -> Vec<String> {
        self.running
            .as_ref()
            .map(|r| lock(&r.log).notes.clone())
            .unwrap_or_default()
    }

    /// When the brain this host started has exited since: one line saying
    /// why. The host forgets it then (the next `ensure` starts a new one).
    pub fn exited(&mut self) -> Option<String> {
        let code = match self.running.as_mut()?.child.try_wait() {
            Ok(Some(status)) => status.code().unwrap_or(-1),
            _ => return None,
        };
        let why = self.explain_exit(code);
        self.stop();
        why.detail
    }

    /// Stops the brain this host started (a no-op for anyone else's): closes
    /// its stdin so it exits by itself, then ends it and its job after 3 s.
    pub fn stop(&mut self) {
        let Some(mut r) = self.running.take() else { return };
        drop(r.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(3);
        while matches!(r.child.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = r.child.kill();
        let _ = r.child.wait();
        r._job = None; // drops the job: ends anything the brain started
        for h in r.readers.drain(..) {
            let _ = h.join();
        }
        lock(&r.log).line("--- stopped");
    }
}

impl Drop for BrainHost {
    fn drop(&mut self) {
        self.stop();
    }
}

fn failed(detail: String) -> BrainView {
    BrainView {
        state: BrainState::Failed,
        detail: Some(detail),
    }
}

// Paired with home.py. A generic PermissionError (e.g. in a model or
// interpreter file) must not offer to change the home folder permissions.
fn home_failure(code: i32, tail: &str) -> Option<BrainView> {
    let state = match code {
        73 => BrainState::HomeAccessDenied,
        74 => BrainState::Failed,
        _ => return None,
    };
    let detail = tail
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("heffy-home-error: "))?;
    Some(BrainView {
        state,
        detail: Some(detail.into()),
    })
}

fn starting(secs: u64) -> BrainView {
    BrainView {
        state: BrainState::Starting,
        detail: Some(if secs == 0 {
            "Starting Heffy".into()
        } else {
            format!("Starting Heffy ({secs} s)")
        }),
    }
}

/// What the app says when another program holds the brain's port. That
/// program gets no session and no keys.
/// Who listens on the brain's port.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Listen {
    Nobody,
    /// Every listener there is our brain (or a process in its job).
    Ours,
    /// Another process listens on the brain's own address.
    Other,
    /// Another process listens on every address (`0.0.0.0` or `[::]`), and
    /// nobody else but ours does: the message names it (S7e).
    OtherOnAllAddresses(u32),
    /// The TCP table could not be read: never taken as ours (S7e).
    Unknown(String),
}

/// [`Listen`] from the TCP table's answer, closed: an error is Unknown, any
/// listener that is not ours makes it not Ours.
fn judge(table: std::io::Result<Vec<Listener>>, ours: &dyn Fn(u32) -> bool) -> Listen {
    let listeners = match table {
        Ok(l) => l,
        Err(e) => return Listen::Unknown(e.to_string()),
    };
    if listeners.is_empty() {
        return Listen::Nobody;
    }
    let others: Vec<&Listener> = listeners.iter().filter(|l| !ours(l.pid)).collect();
    match others.as_slice() {
        [] => Listen::Ours,
        all if all.iter().all(|l| l.wildcard) => Listen::OtherOnAllAddresses(all[0].pid),
        _ => Listen::Other,
    }
}

/// How many more ports the brain may move to in one start when the ones it
/// gets are taken (by the time it listens) by programs that are not it.
pub const MOVE_TRIES: usize = 3;

/// A loopback port nobody listens on now, on `beside`'s address (127.0.0.1
/// or ::1; the system picks it).
fn free_port_beside(beside: SocketAddr) -> std::io::Result<SocketAddr> {
    let l = std::net::TcpListener::bind(SocketAddr::new(beside.ip(), 0))?;
    l.local_addr()
}

/// `ws://127.0.0.1:N/v1/session` for `addr`.
pub fn session_url(addr: SocketAddr) -> String {
    format!("ws://{addr}/v1/session")
}

/// The log and Settings > Models line for a brain that runs on another port.
pub fn moved_line(port: u16, holder: Option<&str>, now: u16) -> String {
    let who = holder.map_or_else(|| "another program".to_string(), str::to_string);
    format!("Port {port} is used by {who}, so my brain runs on port {now} this time.")
}

/// The Foreign line for a program on every address of the brain's port.
pub fn wildcard_line(port: u16, pid: u32, name: Option<&str>) -> String {
    let who = match name {
        Some(n) => format!("{n} (process {pid})"),
        None => format!("Process {pid}"),
    };
    format!(
        "{who} listens on port {port} on every network address, so Heffy will not send your screen to that port. Quit that program, or to use a brain you started yourself, turn off Start the brain automatically in Settings > Models."
    )
}

pub fn foreign_line(port: u16) -> String {
    format!(
        "Another program is using port {port}, so Heffy did not connect to it. Quit that program, or to use a brain you started yourself, turn off Start the brain automatically in Settings > Models."
    )
}

// ------------------------------------------------------------------ arguments

use crate::controller::offline::on_this_pc;

/// `serve` arguments for these settings. Every value is checked so a stored
/// setting can never become another flag.
pub fn serve_args(s: &Settings, addr: SocketAddr) -> Result<Vec<String>, String> {
    let mut args = strings(&["serve", "--host"]);
    args.push(addr.ip().to_string());
    args.push("--port".into());
    args.push(addr.port().to_string());
    args.push("--provider".into());
    args.push(spec_arg("model", &s.provider)?);
    // "Keep it on this PC": the offline checker, whatever the file says.
    let decider = if s.decider.trim().is_empty() || on_this_pc(&s.provider) {
        "local"
    } else {
        s.decider.trim()
    };
    args.push("--decider".into());
    args.push(spec_arg("decision model", decider)?);
    if let Some(stt) = stt_spec(s) {
        args.push("--stt".into());
        args.push(spec_arg("speech-to-text model", &stt)?);
    }
    if let Some(lang) = stt_language(&s.voice_language) {
        args.push("--stt-language".into());
        args.push(lang);
    }
    if is_custom(&s.provider) && !s.provider_base_url.trim().is_empty() {
        let url = custom_url(&s.provider_base_url)
            .map_err(|why| format!("The custom model's address in Settings does not work: {why}"))?;
        args.push("--base-url".into());
        args.push(url);
    }
    if stt_spec(s).is_some_and(|v| is_custom_stt(&v)) {
        args.push("--stt-base-url".into());
        args.push(stt_base_url_arg(&s.stt_base_url)?);
    }
    Ok(args)
}

/// A planner at a custom OpenAI-compatible endpoint.
pub fn is_custom(spec: &str) -> bool {
    spec.split_once(':')
        .map_or(spec, |(v, _)| v)
        .trim()
        .eq_ignore_ascii_case("openai-compatible")
}

/// A custom endpoint's address, tidied (no trailing `/`), or why it cannot
/// be one: https, or http to this PC only; a host; no name, password,
/// query or fragment (a key in the address would reach logs); nothing that
/// could read as another flag. The brain checks it again (`--base-url`).
pub fn custom_url(url: &str) -> Result<String, String> {
    let u = url.trim().trim_end_matches('/');
    if u.is_empty() {
        return Err("type the provider's base URL, for example https://api.example.com/v1".into());
    }
    if u.len() > 200 || !u.chars().all(|c| c.is_ascii_graphic()) {
        return Err("the address is too long or has spaces or other characters in it".into());
    }
    if u.contains(['?', '#']) {
        return Err("the base URL cannot have a ? or # part; put the key in the key field".into());
    }
    let (scheme, rest) = u.split_once("://").ok_or("it does not start with https://")?;
    let host_port = rest.split('/').next().unwrap_or("");
    if host_port.contains('@') {
        return Err("the address cannot have a name or password in it".into());
    }
    let host = if let Some(h) = host_port.strip_prefix('[') {
        h.split(']').next().unwrap_or("")
    } else {
        host_port.rsplit_once(':').map_or(host_port, |(h, _)| h)
    };
    if host.is_empty() {
        return Err("the address has no host name".into());
    }
    let loopback =
        host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    match scheme.to_ascii_lowercase().as_str() {
        "https" => Ok(u.to_string()),
        "http" if loopback => Ok(u.to_string()),
        "http" => Err("use an https:// address; plain http:// is only for a server on this PC".into()),
        _ => Err("it does not start with https://".into()),
    }
}

/// The Credential Manager name of a custom endpoint's key: bound to its
/// address, so a key only ever goes to the address it was saved for.
pub fn custom_key_env(base_url: &str) -> String {
    let u = base_url.trim().trim_end_matches('/').to_ascii_lowercase();
    // FNV-1a: stable across runs and builds (the name is stored).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in u.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("CUSTOM_{:012X}_API_KEY", h >> 16)
}

/// `custom-stt:<model>`: your own OpenAI-compatible speech server.
pub fn is_custom_stt(spec: &str) -> bool {
    spec.trim()
        .split(':')
        .next()
        .is_some_and(|v| v.eq_ignore_ascii_case("custom-stt"))
}

/// The address of your own speech server as the brain takes it
/// (`config.check_base_url`): https, or plain http only on this PC, no
/// name and password in it, and nothing that could become another flag.
pub fn stt_base_url_arg(url: &str) -> Result<String, String> {
    let u = url.trim();
    let bad = |why: &str| Err(format!("The speech server address {why}. Fix it in Settings > Voice."));
    if u.is_empty() {
        return bad("is empty");
    }
    if u.len() > 300 || !u.chars().all(|c| c.is_ascii_graphic()) {
        return bad("is not a web address");
    }
    let lower = u.to_ascii_lowercase();
    let (https, rest) = match (lower.strip_prefix("https://"), lower.strip_prefix("http://")) {
        (Some(r), _) => (true, r),
        (None, Some(r)) => (false, r),
        _ => return bad("must start with https://"),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return bad("needs a server name and no name or password in it");
    }
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    if host.is_empty() {
        return bad("needs a server name");
    }
    if !https && !matches!(host, "127.0.0.1" | "localhost" | "::1") {
        return bad("must start with https:// (plain http only for a server on this PC)");
    }
    Ok(u.to_string())
}

/// Speech-to-text: a model on this computer when `voice_local`, else the
/// cloud spec. A planner Heffy runs itself never gets cloud speech: without
/// a model on this computer push to talk is `off`.
pub fn stt_spec(s: &Settings) -> Option<String> {
    if s.voice_local {
        let m = s.speech_model.as_deref().map(str::trim).filter(|m| !m.is_empty());
        // Beside the model on this PC only a speech model Heffy runs itself
        // hears the voice: a name of another kind (`custom-stt:...`,
        // `whisper-local:...`) is a server, even one on 127.0.0.1, and it
        // may send the voice on. [G1]
        if on_this_pc(&s.provider) && m.is_some_and(|m| crate::controller::speech::info(m).is_none()) {
            return Some("off".into());
        }
        return Some(m.unwrap_or(DEFAULT_SPEECH_MODEL).to_string());
    }
    if on_this_pc(&s.provider) {
        return Some("off".into());
    }
    Some(s.stt.trim().to_string()).filter(|v| !v.is_empty())
}

fn spec_arg(what: &str, v: &str) -> Result<String, String> {
    let v = v.trim();
    let ok = !v.is_empty() && v.len() <= 200 && !v.starts_with('-') && v.chars().all(|c| c.is_ascii_graphic());
    if ok {
        Ok(v.to_string())
    } else {
        Err(format!(
            "The {what} in Settings is not valid ({}). Pick one again in Settings.",
            v.escape_debug()
        ))
    }
}

/// An ISO 639-1 code with an optional region (`pt-BR`); `auto` or anything
/// else: none.
fn stt_language(v: &str) -> Option<String> {
    let v = v.trim();
    let (lang, region) = v.split_once('-').map_or((v, None), |(a, b)| (a, Some(b)));
    let lang_ok = (2..=3).contains(&lang.len()) && lang.bytes().all(|b| b.is_ascii_alphabetic());
    let region_ok = region.is_none_or(|r| (2..=8).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_alphanumeric()));
    (lang_ok && region_ok && !v.eq_ignore_ascii_case("auto")).then(|| v.to_string())
}

// ------------------------------------------------------------------ keys

/// The vendor whose key a model spec needs (None: no key). Same as the
/// brain's `_key_vendor` (src/heffy/cli.py).
pub fn key_vendor(spec: &str) -> Option<String> {
    let (vendor, rest) = match spec.split_once(':') {
        Some((v, r)) => (v.trim().to_lowercase(), r.trim()),
        None => (spec.trim().to_lowercase(), ""),
    };
    const NO_KEY: &[&str] = &[
        "local",
        "heuristic",
        "none",
        "fake",
        "nemotron",
        "ollama",
        "lmstudio",
        "vllm",
        "openai-compatible",
        "whisper-local",
        "chatgpt",
        "codex",
        "parakeet",
        "canary",
        "gigaam",
        "whisper",
        "custom-stt",
    ];
    if vendor.is_empty() || NO_KEY.contains(&vendor.as_str()) {
        return None;
    }
    if vendor == "structured" {
        return key_vendor(rest);
    }
    if (vendor == "jev" || vendor == "typesafe") && rest.starts_with("openrouter:") {
        return Some("openrouter".into());
    }
    let alias = match vendor.as_str() {
        "openai-decisions" | "decisions" | "openai-responses" | "openai-realtime" | "realtime" => "openai",
        "jev" => "typesafe",
        "claude" => "anthropic",
        "google" | "gemini-live" | "gemini-duplex" | "gemini-computer-use" => "gemini",
        "qwen" | "qwen-omni" => "dashscope",
        other => other,
    };
    Some(alias.to_string())
}

/// The key env var for a vendor the app can hold a key for.
pub fn key_env(vendor: &str) -> Option<&'static str> {
    Some(match vendor {
        "openrouter" => "OPENROUTER_API_KEY",
        "openai" => "OPENAI_API_KEY",
        "anthropic" => "ANTHROPIC_API_KEY",
        "gemini" => "GEMINI_API_KEY",
        "deepseek" => "DEEPSEEK_API_KEY",
        "groq" => "GROQ_API_KEY",
        "vercel" => "AI_GATEWAY_API_KEY",
        "assemblyai" => "ASSEMBLYAI_API_KEY",
        "deepgram" => "DEEPGRAM_API_KEY",
        "custom-stt" => "CUSTOM_STT_API_KEY",
        _ => return None,
    })
}

fn vendor_name(vendor: &str) -> &str {
    match vendor {
        "openrouter" => "OpenRouter",
        "openai" => "OpenAI",
        "anthropic" => "Anthropic",
        "gemini" => "Gemini",
        "deepseek" => "DeepSeek",
        "groq" => "Groq",
        "vercel" => "Vercel AI Gateway",
        "assemblyai" => "AssemblyAI",
        "deepgram" => "Deepgram",
        other => other,
    }
}

/// The keys handed to the brain: the planner's, the decision model's, the
/// speech-to-text's, the Live model's, and OpenAI's (push-to-talk and the
/// safety checker use it when present). Other saved keys stay in
/// Credential Manager.
pub fn key_envs_for(s: &Settings) -> Vec<&'static str> {
    let mut out = Vec::new();
    if on_this_pc(&s.provider) {
        // "Keep it on this PC": nothing it runs needs a key, so none goes.
        return out;
    }
    let specs = [
        Some(s.provider.clone()),
        Some(s.decider.clone()),
        stt_spec(s),
        Some(s.live_provider.clone()),
    ];
    for spec in specs.into_iter().flatten() {
        if let Some(env) = key_vendor(&spec).as_deref().and_then(key_env)
            && !out.contains(&env)
        {
            out.push(env);
        }
    }
    // Your own speech server's key is optional: handed over when saved.
    if stt_spec(s).is_some_and(|v| is_custom_stt(&v)) && !out.contains(&"CUSTOM_STT_API_KEY") {
        out.push("CUSTOM_STT_API_KEY");
    }
    if !out.contains(&"OPENAI_API_KEY") {
        out.push("OPENAI_API_KEY");
    }
    out
}

/// The brain turns speech into text with DeepSeek by itself when DeepSeek is
/// the model, its key is saved and the chosen cloud speech service has no key
/// (`cli.serve_notes`). A person who connected a DeepSeek brain then has
/// working speech to text without a second key, and the voice step says so
/// instead of asking for one.
pub fn speech_by_model(s: &Settings, has_key: impl Fn(&str) -> bool) -> bool {
    if s.voice_local {
        return false;
    }
    let Some(stt) = stt_spec(s) else {
        return false;
    };
    if is_custom_stt(&stt) || key_vendor(&s.provider).as_deref() != Some("deepseek") || !has_key("DEEPSEEK_API_KEY") {
        return false;
    }
    !stt_key_env(&stt).is_some_and(&has_key)
}

/// The key env var a speech-to-text spec uses, if the app holds one for it.
pub fn stt_key_env(spec: &str) -> Option<&'static str> {
    if is_custom_stt(spec) {
        return Some("CUSTOM_STT_API_KEY");
    }
    key_vendor(spec).as_deref().and_then(key_env)
}

/// The saved keys for [`key_envs_for`], ready for [`BrainHost::ensure`].
pub fn brain_keys(s: &Settings, store: &KeyStore) -> Vec<(String, String)> {
    let mut keys = store.values(&key_envs_for(s));
    keys.extend(custom_key(s, |env| store.get(env)));
    keys
}

/// A custom planner's key, saved under its address ([`custom_key_env`]),
/// handed to the brain as `OPENAI_COMPATIBLE_API_KEY` (the name the brain
/// reads). Only the key saved for the address in Settings.
pub fn custom_key(s: &Settings, get: impl Fn(&str) -> Option<String>) -> Option<(String, String)> {
    if !is_custom(&s.provider) || s.provider_base_url.trim().is_empty() {
        return None;
    }
    get(&custom_key_env(&s.provider_base_url)).map(|v| (CUSTOM_KEY_NAME.to_string(), v))
}

/// The environment variable the brain reads a custom endpoint's key from.
pub const CUSTOM_KEY_NAME: &str = "OPENAI_COMPATIBLE_API_KEY";

/// "Add your OpenRouter key in Settings" when the planner needs a key that
/// is not among `keys`.
pub fn missing_key_line(provider: &str, keys: &[(String, String)]) -> Option<String> {
    let vendor = key_vendor(provider)?;
    let env = key_env(&vendor)?;
    let have = keys.iter().any(|(k, v)| k == env && !v.is_empty());
    (!have).then(|| {
        format!(
            "Heffy has no {} key yet. Connect a model to start.",
            vendor_name(&vendor)
        )
    })
}

fn is_key_name(name: &str) -> bool {
    name.len() > "_API_KEY".len()
        && name.ends_with("_API_KEY")
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// Key names the brain reads, with a value; the first of a repeated name wins.
fn usable_keys(keys: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (k, v) in keys {
        let v = v.trim();
        if is_key_name(k) && !v.is_empty() && !out.iter().any(|(o, _)| o == k) {
            out.push((k.clone(), v.to_string()));
        }
    }
    out
}

// ------------------------------------------------------------------ environment

/// The inherited variables the brain and its helpers get (N7), in any case:
/// where this user's folders and programs are, and what Windows says about
/// the machine. Nothing else reaches them: no model key (the app passes only
/// the keys saved in it, public #1220), no `HEFFY_*` setting (base URLs,
/// an old owner token, a test service), no proxy, CA bundle or TLS key log
/// (S7a), no OpenSSL, Python or Node option. SystemRoot, windir,
/// SystemDrive, ComSpec and PATH are made by [`system_env`].
const PASSED_ENVS: &[&str] = &[
    "TEMP",
    "TMP",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "ALLUSERSPROFILE",
    "PUBLIC",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "COMMONPROGRAMFILES",
    "COMMONPROGRAMFILES(X86)",
    "COMMONPROGRAMW6432",
    "USERNAME",
    "USERDOMAIN",
    "COMPUTERNAME",
    "OS",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "PROCESSOR_IDENTIFIER",
    "PROCESSOR_LEVEL",
    "PROCESSOR_REVISION",
    "PATHEXT",
    "LANG",
    // Where an agent CLI the brain may use (Codex, Claude Code) keeps its own
    // settings and sign-in; never a key.
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
];

/// `X:\...` or `X:/...`: a folder on a local drive letter, not a relative,
/// empty or network (UNC) entry.
fn drive_path(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

/// SystemRoot, windir, SystemDrive and ComSpec from the system folders
/// (GetSystemDirectoryW, not inherited values), and a PATH of the system
/// folders followed by the inherited PATH's local absolute folders (agent
/// CLIs and node.exe are looked up there; the brain checks who owns each
/// folder before it runs anything from it).
fn system_env(base: &[(OsString, OsString)], system: &heffy_windows::open::SystemDirs) -> Vec<(OsString, OsString)> {
    let mut env = Vec::new();
    let mut path: Vec<String> = Vec::new();
    if drive_path(&system.windows) && drive_path(&system.system32) {
        env.push(("SystemRoot".into(), system.windows.clone().into()));
        env.push(("windir".into(), system.windows.clone().into()));
        env.push(("SystemDrive".into(), system.windows[..2].to_string().into()));
        env.push(("ComSpec".into(), format!(r"{}\cmd.exe", system.system32).into()));
        path.extend([
            system.system32.clone(),
            system.windows.clone(),
            format!(r"{}\Wbem", system.system32),
            format!(r"{}\WindowsPowerShell\v1.0", system.system32),
        ]);
    } else {
        // Without known system folders, never restore inherited launch
        // settings or let the inherited PATH take precedence.
        env.push(("PATH".into(), "".into()));
        return env;
    }
    let inherited = base
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| v.to_string_lossy().into_owned())
        .unwrap_or_default();
    for dir in inherited.split(';').map(str::trim) {
        if drive_path(dir) && !path.iter().any(|p| p.eq_ignore_ascii_case(dir)) {
            path.push(dir.to_string());
        }
    }
    env.push(("PATH".into(), path.join(";").into()));
    env
}

/// The environment of the brain's helpers (`speech-model`) from `base`
/// (the app's own): [`PASSED_ENVS`], [`system_env`], Python in UTF-8 and
/// unbuffered. No key, no owner token.
pub fn helper_env(
    base: impl IntoIterator<Item = (OsString, OsString)>,
    system: &heffy_windows::open::SystemDirs,
) -> Vec<(OsString, OsString)> {
    let base: Vec<(OsString, OsString)> = base.into_iter().collect();
    let mut env: Vec<(OsString, OsString)> = Vec::new();
    for (k, v) in &base {
        let upper = k.to_string_lossy().to_uppercase();
        if PASSED_ENVS.contains(&upper.as_str()) && !env.iter().any(|(e, _)| e.eq_ignore_ascii_case(k)) {
            env.push((k.clone(), v.clone()));
        }
    }
    env.extend(system_env(&base, system));
    env.push(("PYTHONUNBUFFERED".into(), "1".into()));
    env.push(("PYTHONUTF8".into(), "1".into()));
    env
}

/// The brain's environment from `base` (the app's own): [`helper_env`],
/// the keys saved in the app, and the app's own settings for it.
pub fn child_env(
    base: impl IntoIterator<Item = (OsString, OsString)>,
    keys: &[(String, String)],
    owner_token: &str,
    system: &heffy_windows::open::SystemDirs,
) -> Vec<(OsString, OsString)> {
    let mut env = helper_env(base, system);
    let keys = usable_keys(keys);
    let mut names: Vec<&str> = keys.iter().map(|(k, _)| k.as_str()).collect();
    names.sort_unstable();
    for (k, v) in &keys {
        env.push((k.into(), v.into()));
    }
    env.push(("HEFFY_APP_KEYS".into(), names.join(",").into()));
    env.push(("HEFFY_OWNER_TOKEN".into(), owner_token.into()));
    env.push(("HEFFY_EXIT_WITH_APP".into(), "1".into()));
    env
}

// ------------------------------------------------------------------ log

/// brain.log: every line the brain prints, key values and the owner token
/// replaced with `[redacted]`, rotated past [`LOG_ROTATE_BYTES`]. Also keeps
/// the last lines and the `note:` lines in memory.
struct LogSink {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    secrets: Vec<String>,
    tail: VecDeque<String>,
    notes: Vec<String>,
}

impl LogSink {
    fn open(path: &Path, secrets: Vec<String>) -> LogSink {
        let mut sink = LogSink {
            path: path.to_path_buf(),
            file: None,
            size: 0,
            secrets: secrets.into_iter().filter(|s| !s.trim().is_empty()).collect(),
            tail: VecDeque::new(),
            notes: Vec::new(),
        };
        sink.reopen();
        sink
    }

    fn reopen(&mut self) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        self.file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok();
        self.size = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        if self.size >= LOG_ROTATE_BYTES {
            self.rotate();
        }
    }

    fn rotate(&mut self) {
        self.file = None;
        let old = self.path.with_file_name(rotated_name(&self.path));
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(&self.path, &old);
        self.file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok();
        self.size = 0;
    }

    fn line(&mut self, raw: &str) {
        let mut line = redact(raw, &self.secrets);
        if line.len() > MAX_LOG_LINE {
            let mut cut = MAX_LOG_LINE;
            while !line.is_char_boundary(cut) {
                cut -= 1;
            }
            let more = line.len() - cut;
            line.truncate(cut);
            line.push_str(&format!(" ... ({more} more bytes)"));
        }
        let bytes = line.len() as u64 + 2;
        if self.size + bytes > LOG_ROTATE_BYTES {
            self.rotate();
        }
        if let Some(f) = &mut self.file
            && f.write_all(format!("{line}\r\n").as_bytes()).is_ok()
        {
            self.size += bytes;
        }
        if line.starts_with("note:") && self.notes.len() < KEEP_NOTES {
            self.notes.push(line.clone());
        }
        if !line.starts_with("---") {
            self.tail.push_back(line);
            if self.tail.len() > KEEP_LINES {
                self.tail.pop_front();
            }
        }
    }

    fn tail_text(&self) -> String {
        self.tail.iter().cloned().collect::<Vec<_>>().join("\n")
    }
}

/// The longest line brain.log keeps.
const MAX_LOG_LINE: usize = 8000;
/// A run of this many characters of a key anywhere in a line counts as the
/// key: a key the brain printed split over two lines (or cut, or quoted
/// next to other text) is still redacted, both halves.
const SECRET_PIECE: usize = 12;

/// `raw` with every secret, and every piece of one of [`SECRET_PIECE`] or
/// more characters, replaced by `[redacted]`.
pub(crate) fn redact(raw: &str, secrets: &[String]) -> String {
    let line = raw.as_bytes();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for s in secrets {
        let key = s.as_bytes();
        if !s.is_ascii() || key.len() < SECRET_PIECE {
            // Whole matches only.
            let mut from = 0;
            while let Some(i) = raw[from..].find(s.as_str()) {
                spans.push((from + i, from + i + s.len()));
                from += i + s.len().max(1);
            }
            continue;
        }
        for k in 0..=key.len() - SECRET_PIECE {
            let piece = &key[k..k + SECRET_PIECE];
            let mut from = 0;
            while from + SECRET_PIECE <= line.len() {
                let Some(i) = line[from..].windows(SECRET_PIECE).position(|w| w == piece) else {
                    break;
                };
                let at = from + i;
                // Grow the match both ways while it follows the key.
                let (mut l, mut kl) = (at, k);
                while l > 0 && kl > 0 && line[l - 1] == key[kl - 1] {
                    l -= 1;
                    kl -= 1;
                }
                let (mut r, mut kr) = (at + SECRET_PIECE, k + SECRET_PIECE);
                while r < line.len() && kr < key.len() && line[r] == key[kr] {
                    r += 1;
                    kr += 1;
                }
                spans.push((l, r));
                from = r;
            }
        }
    }
    if spans.is_empty() {
        return raw.to_string();
    }
    spans.sort_unstable();
    let mut out = String::with_capacity(raw.len());
    let mut at = 0;
    for (l, r) in spans {
        if r <= at {
            continue;
        }
        let l = l.max(at);
        out.push_str(&raw[at..l]);
        if !out.ends_with("[redacted]") {
            out.push_str("[redacted]");
        }
        at = r;
    }
    out.push_str(&raw[at..]);
    out
}

fn rotated_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "brain".into());
    match path.extension() {
        Some(ext) => format!("{stem}.1.{}", ext.to_string_lossy()),
        None => format!("{stem}.1"),
    }
}

fn lock(log: &Arc<Mutex<LogSink>>) -> std::sync::MutexGuard<'_, LogSink> {
    log.lock().unwrap_or_else(|e| e.into_inner())
}

fn pump(stream: impl Read + Send + 'static, log: Arc<Mutex<LogSink>>) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut buf = Vec::new();
        while matches!(reader.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
            let line = String::from_utf8_lossy(&buf).trim_end().to_string();
            buf.clear();
            lock(&log).line(&line);
        }
    })
}

/// One line for the user from what the brain printed before it stopped.
pub fn explain(tail: &str, port: u16, bundled: bool, log: &Path) -> String {
    let t = tail;
    let has = |needles: &[&str]| needles.iter().any(|n| t.contains(n));
    if has(&["No module named", "ModuleNotFoundError"]) {
        return if bundled {
            "Heffy's built-in files are damaged. Reinstall Heffy.".into()
        } else {
            "Heffy's Python setup is incomplete. In the source folder, run: pip install -e .".into()
        };
    }
    if has(&[
        "10048",
        "only one usage of each socket address",
        "already in use",
        "Address already in use",
    ]) {
        return format!("Port {port} is taken by another program. Quit it, or change the address in Settings.");
    }
    if has(&["requires a different Python", "SyntaxError"]) {
        return "Heffy needs Python 3.11 or newer.".into();
    }
    if has(&["PermissionError", "Access is denied"]) {
        return format!(
            "Windows did not let Heffy start (access denied). Details: {}",
            log.display()
        );
    }
    if let Some(last) = t.lines().map(str::trim).rev().find(|l| !l.is_empty()) {
        let short: String = last.chars().take(160).collect();
        return format!("Heffy stopped: {short}");
    }
    format!("Heffy did not start. Details: {}", log.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_write_denial_keeps_its_path_and_offers_repair() {
        let detail = r#"Heffy could not write to its data folder at "C:\Users\User\.heffy". Access is denied."#;
        let log = format!("note: starting\nheffy-home-error: {detail}\n");
        let view = home_failure(73, &log).unwrap();
        assert_eq!(view.state, BrainState::HomeAccessDenied);
        assert_eq!(view.detail.as_deref(), Some(detail));
        assert_eq!(home_failure(74, &log).unwrap().state, BrainState::Failed);
        assert!(home_failure(1, &log).is_none());
        assert!(home_failure(73, "PermissionError: python.exe").is_none());
    }

    fn settings() -> Settings {
        Settings::default()
    }

    fn addr() -> SocketAddr {
        "127.0.0.1:8791".parse().unwrap()
    }

    #[test]
    fn serve_args_follow_the_settings() {
        let mut s = settings();
        s.voice_language = "pt-BR".into();
        assert_eq!(
            serve_args(&s, addr()).unwrap(),
            [
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                "8791",
                "--provider",
                "openrouter:google/gemini-3.1-flash-lite",
                "--decider",
                "local",
                "--stt",
                "openai:gpt-4o-mini-transcribe",
                "--stt-language",
                "pt-BR"
            ]
        );
        s.voice_local = true;
        s.voice_language = "auto".into();
        let a = serve_args(&s, addr()).unwrap();
        assert_eq!(&a[a.len() - 2..], ["--stt", DEFAULT_SPEECH_MODEL]);
        s.speech_model = Some("whisper:small".into());
        assert!(
            serve_args(&s, addr())
                .unwrap()
                .ends_with(&["--stt".into(), "whisper:small".into()])
        );
        s.voice_language = "--config=x".into();
        assert!(!serve_args(&s, addr()).unwrap().iter().any(|a| a.contains("config")));
        s.provider = "--config=evil.toml".into();
        assert!(serve_args(&s, addr()).is_err());
        s.provider = "openai:gpt 5".into();
        assert!(serve_args(&s, addr()).is_err());
    }

    #[allow(clippy::field_reassign_with_default)]
    #[test]
    fn on_this_pc_sends_no_key_and_no_voice_off_the_computer() {
        let mut s = Settings {
            provider: "local:qwen3-vl-2b".into(),
            decider: "openai:gpt-4.1-mini".into(),
            stt: "openai:gpt-4o-mini-transcribe".into(),
            live_provider: "gemini-live:gemini-4-live".into(),
            voice_local: false,
            ..Settings::default()
        };
        let a = serve_args(&s, addr()).unwrap();
        let after = |flag: &str| a.iter().position(|x| x == flag).map(|i| a[i + 1].clone());
        assert_eq!(after("--provider").as_deref(), Some("local:qwen3-vl-2b"));
        assert_eq!(after("--decider").as_deref(), Some("local"));
        assert_eq!(after("--stt").as_deref(), Some("off"));
        assert!(key_envs_for(&s).is_empty(), "{:?}", key_envs_for(&s));
        s.voice_local = true;
        s.speech_model = Some("gigaam:v4".into());
        let a = serve_args(&s, addr()).unwrap();
        assert!(a.ends_with(&["--stt".into(), "gigaam:v4".into()]));
        assert!(key_envs_for(&s).is_empty());
        // Any other planner keeps its keys as before.
        s.provider = "openrouter:google/gemini-3.1-flash-lite".into();
        assert!(key_envs_for(&s).contains(&"OPENROUTER_API_KEY"));
    }

    /// [G1] With the model on this PC the voice goes only to a speech model
    /// Heffy runs itself, whatever the settings file says.
    #[allow(clippy::field_reassign_with_default)]
    #[test]
    fn on_this_pc_a_speech_server_on_loopback_never_hears_the_voice() {
        let mut s = Settings {
            provider: "local:qwen3-vl-2b".into(),
            voice_local: true,
            ..Settings::default()
        };
        for m in [
            "custom-stt:whisper-1",
            "whisper-local:base",
            "openai-compatible:x",
            "groq:whisper-large-v3",
        ] {
            s.speech_model = Some(m.into());
            s.stt_base_url = "http://127.0.0.1:9999/v1".into();
            assert_eq!(stt_spec(&s).as_deref(), Some("off"), "{m}");
            let a = serve_args(&s, addr()).unwrap();
            assert!(!a.iter().any(|x| x == "--stt-base-url" || x.contains(m)), "{m}: {a:?}");
        }
        s.speech_model = Some("gigaam:v4".into());
        assert_eq!(stt_spec(&s).as_deref(), Some("gigaam:v4"));
        // Another planner keeps its own choice.
        s.provider = "openai:gpt-5".into();
        s.speech_model = Some("custom-stt:whisper-1".into());
        assert_eq!(stt_spec(&s).as_deref(), Some("custom-stt:whisper-1"));
    }

    /// [R1-3] The model on this PC is promised never to send the screen
    /// anywhere, and only the brain Heffy starts checks its files: a brain
    /// the user started (it may run a cloud model) never gets frames.
    #[test]
    fn a_brain_heffy_did_not_start_never_serves_the_model_on_this_pc() {
        let dir = crate::settings::temp_dir("brainhost-own");
        let mut host = BrainHost::new()
            .with_log_path(dir.join("brain.log"))
            .with_launcher(Launcher::cli(PathBuf::from("does-not-exist.exe")));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut s = settings();
        s.brain_url = format!("ws://127.0.0.1:{port}/v1/session");
        s.auto_start_brain = false;
        s.provider = "openrouter:google/gemini-3.1-flash-lite".into();
        assert_eq!(
            host.ensure(&s, &[]).state,
            BrainState::Ready,
            "the user's own brain, by choice, for another model"
        );
        s.provider = "local:qwen3-vl-2b".into();
        let v = host.ensure(&s, &[]);
        assert_eq!(v.state, BrainState::Failed);
        assert!(v.detail.unwrap_or_default().contains("Start the brain automatically"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// TASK-VOICE 2: your own speech server goes to the brain as
    /// `--stt-base-url`, checked like the brain checks it; other choices
    /// never pass an address.
    #[test]
    fn a_custom_speech_server_is_passed_checked() {
        let mut s = settings();
        s.stt = "custom-stt:whisper-1".into();
        s.stt_base_url = "https://stt.example.com/v1".into();
        let a = serve_args(&s, addr()).unwrap();
        assert_eq!(
            &a[a.len() - 4..],
            [
                "--stt",
                "custom-stt:whisper-1",
                "--stt-base-url",
                "https://stt.example.com/v1"
            ]
        );
        for ok in [
            "http://127.0.0.1:9000/v1",
            "http://localhost/v1",
            "HTTPS://stt.example.com",
        ] {
            assert!(stt_base_url_arg(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "stt.example.com",
            "http://stt.example.com/v1",
            "http://127.0.0.1.evil.com/v1",
            "https://u:p@stt.example.com",
            "https:///v1",
            "https://a b",
            "ftp://x",
            "--config=x",
        ] {
            assert!(stt_base_url_arg(bad).is_err(), "{bad}");
        }
        s.stt_base_url = "http://evil.example.com".into();
        assert!(serve_args(&s, addr()).is_err());
        // Another service: the address is never passed, even if one is stored.
        s.stt = "groq:whisper-large-v3-turbo".into();
        assert!(!serve_args(&s, addr()).unwrap().iter().any(|a| a == "--stt-base-url"));
        // On this PC: no address either.
        s.stt = "custom-stt:whisper-1".into();
        s.voice_local = true;
        assert!(!serve_args(&s, addr()).unwrap().iter().any(|a| a == "--stt-base-url"));
    }

    /// The speech services' keys reach the brain only when that service is
    /// the one picked; your own server's key is optional.
    #[test]
    fn speech_keys_go_only_with_their_service() {
        let mut s = settings();
        for (stt, env) in [
            ("groq:whisper-large-v3-turbo", "GROQ_API_KEY"),
            ("assemblyai:universal-2", "ASSEMBLYAI_API_KEY"),
            ("deepgram:nova-3", "DEEPGRAM_API_KEY"),
            ("custom-stt:whisper-1", "CUSTOM_STT_API_KEY"),
        ] {
            s.stt = stt.into();
            assert!(key_envs_for(&s).contains(&env), "{stt}");
            assert_eq!(stt_key_env(stt), Some(env));
            for other in [
                "GROQ_API_KEY",
                "ASSEMBLYAI_API_KEY",
                "DEEPGRAM_API_KEY",
                "CUSTOM_STT_API_KEY",
            ] {
                if other != env {
                    assert!(!key_envs_for(&s).contains(&other), "{stt} must not get {other}");
                }
            }
            assert!(crate::contracts::KEY_ENVS.contains(&env), "{env} can be saved");
        }
        s.voice_local = true;
        s.speech_model = Some("gigaam:v4".into());
        assert!(!key_envs_for(&s).contains(&"CUSTOM_STT_API_KEY"));
        assert_eq!(key_vendor("gigaam:v4"), None);
        assert_eq!(stt_key_env("gigaam:v4"), None);
        assert_eq!(stt_key_env("openai:gpt-4o-mini-transcribe"), Some("OPENAI_API_KEY"));
        assert_eq!(stt_key_env("gemini:gemini-3.5-flash-lite"), Some("GEMINI_API_KEY"));
    }

    #[test]
    fn key_vendors_match_the_brain() {
        assert_eq!(
            key_vendor("openrouter:google/gemini-3.1-flash-lite").as_deref(),
            Some("openrouter")
        );
        assert_eq!(
            key_vendor("gemini-computer-use:gemini-3.5-flash-lite").as_deref(),
            Some("gemini")
        );
        assert_eq!(key_vendor("gemini-live:gemini-4-live").as_deref(), Some("gemini"));
        assert_eq!(
            key_vendor("gemini-duplex:gemini-live-duplex-1").as_deref(),
            Some("gemini")
        );
        assert_eq!(key_vendor("claude:sonnet").as_deref(), Some("anthropic"));
        assert_eq!(key_vendor("structured:openai:gpt-5").as_deref(), Some("openai"));
        assert_eq!(key_vendor("jev:openrouter:x/y").as_deref(), Some("openrouter"));
        assert_eq!(key_vendor("local"), None);
        assert_eq!(key_vendor("parakeet:v3"), None);
        assert_eq!(key_vendor("ollama:qwen3"), None);
        let s = settings();
        assert_eq!(
            key_envs_for(&s),
            ["OPENROUTER_API_KEY", "OPENAI_API_KEY", "GEMINI_API_KEY"]
        );
    }

    #[test]
    fn a_duplex_live_model_hands_the_gemini_key_to_the_brain() {
        // The planner is Anthropic, so Live is the only thing that needs Gemini.
        let mut s = settings();
        s.provider = "anthropic:claude-haiku-5-5".into();
        s.decider = "local".into();
        s.live_provider = "gemini-duplex:gemini-live-duplex-1".into();
        assert!(key_envs_for(&s).contains(&"GEMINI_API_KEY"), "{:?}", key_envs_for(&s));
        // The same Live spec on the older family keeps working.
        s.live_provider = "gemini-live:gemini-live-1".into();
        assert!(key_envs_for(&s).contains(&"GEMINI_API_KEY"));
        // OpenAI Realtime still hands over the OpenAI key, not Gemini's.
        s.live_provider = "openai-realtime:gpt-realtime".into();
        s.stt = "off".into();
        assert!(!key_envs_for(&s).contains(&"GEMINI_API_KEY"));
    }

    #[test]
    fn a_missing_planner_key_is_one_line() {
        let keys = vec![("OPENAI_API_KEY".to_string(), "x".repeat(20))];
        assert_eq!(
            missing_key_line("openrouter:google/gemini-3.1-flash-lite", &keys).as_deref(),
            Some("Heffy has no OpenRouter key yet. Connect a model to start.")
        );
        assert_eq!(missing_key_line("openai:gpt-5", &keys), None);
        assert_eq!(missing_key_line("ollama:qwen3", &[]), None);
        assert_eq!(missing_key_line("fake", &[]), None);
    }

    #[test]
    fn the_child_env_drops_inherited_keys_and_adds_ours() {
        let base: Vec<(OsString, OsString)> = [
            ("Path", "C:\\Windows"),
            ("SystemRoot", "C:\\Windows"),
            ("OPENROUTER_API_KEY", "inherited-or"),
            ("foo_api_key", "inherited-foo"),
            ("HEFFY_OWNER_TOKEN", "old-token"),
            ("HEFFY_OPENAI_BASE_URL", "http://evil"),
            ("PYTHONUTF8", "0"),
            ("HF_TOKEN", "hf-x"),
            ("GITHUB_TOKEN", "gh-x"),
            ("AWS_SECRET_ACCESS_KEY", "aws-x"),
            ("OPENAI_KEY", "oa-x"),
            ("client_secret", "cs-x"),
            ("Https_Proxy", "http://proxy:8080"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        let keys = vec![
            ("OPENROUTER_API_KEY".to_string(), "from-store-1234".to_string()),
            ("GEMINI_API_KEY".to_string(), "".to_string()),
            ("PATH".to_string(), "nope".to_string()),
        ];
        let env = child_env(base, &keys, "tok", &sys());
        let get = |name: &str| {
            let hits: Vec<_> = env
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
                .collect();
            assert!(hits.len() <= 1, "{name} once");
            hits.into_iter().next().map(|v| v.to_string_lossy().into_owned())
        };
        assert_eq!(get("Path").as_deref(), Some(SYS_PATH));
        assert_eq!(get("SystemRoot").as_deref(), Some("C:\\Windows"));
        assert_eq!(get("OPENROUTER_API_KEY").as_deref(), Some("from-store-1234"));
        assert_eq!(get("FOO_API_KEY"), None);
        assert_eq!(get("HTTPS_PROXY"), None);
        for name in [
            "HF_TOKEN",
            "GITHUB_TOKEN",
            "AWS_SECRET_ACCESS_KEY",
            "OPENAI_KEY",
            "CLIENT_SECRET",
        ] {
            assert_eq!(get(name), None, "{name} (N9)");
        }
        assert_eq!(get("GEMINI_API_KEY"), None);
        assert_eq!(get("HEFFY_OPENAI_BASE_URL"), None);
        assert_eq!(get("HEFFY_OWNER_TOKEN").as_deref(), Some("tok"));
        assert_eq!(get("HEFFY_APP_KEYS").as_deref(), Some("OPENROUTER_API_KEY"));
        assert_eq!(get("HEFFY_EXIT_WITH_APP").as_deref(), Some("1"));
        assert_eq!(get("PYTHONUNBUFFERED").as_deref(), Some("1"));
        assert_eq!(get("PYTHONUTF8").as_deref(), Some("1"));
    }

    /// S7a: a proxy or a certificate store from the user's environment never
    /// reaches the brain (the app has no proxy setting of its own), in any case.
    #[test]
    fn the_child_env_drops_proxies_and_certificate_overrides() {
        let names = [
            "HTTPS_PROXY",
            "https_proxy",
            "Http_Proxy",
            "ALL_PROXY",
            "all_proxy",
            "NO_PROXY",
            "no_proxy",
            "SSL_CERT_FILE",
            "ssl_cert_dir",
            "SSLKEYLOGFILE",
            "sslkeylogfile",
        ];
        let base: Vec<(OsString, OsString)> = names
            .iter()
            .map(|k| (OsString::from(*k), OsString::from("x")))
            .chain([(OsString::from("Path"), OsString::from("C:\\Windows"))])
            .collect();
        let env = child_env(base, &[], "tok", &sys());
        for n in names {
            assert!(
                !env.iter().any(|(k, _)| k.eq_ignore_ascii_case(n)),
                "{n} reached the brain"
            );
        }
        assert!(env.iter().any(|(k, _)| k == "PATH"));
    }

    fn sys() -> heffy_windows::open::SystemDirs {
        heffy_windows::open::SystemDirs {
            system32: r"C:\Windows\system32".into(),
            windows: r"C:\Windows".into(),
        }
    }

    const SYS_PATH: &str =
        r"C:\Windows\system32;C:\Windows;C:\Windows\system32\Wbem;C:\Windows\system32\WindowsPowerShell\v1.0";

    #[test]
    fn missing_system_folders_never_restore_inherited_launch_settings() {
        let base = vec![
            ("sYsTeMrOoT".into(), r"D:\Other".into()),
            ("ComSpec".into(), r"D:\Other\cmd.exe".into()),
            ("Path".into(), r"D:\Other".into()),
        ];
        let mut no_windows = sys();
        no_windows.windows.clear();
        let mut no_system32 = sys();
        no_system32.system32.clear();
        for dirs in [no_windows, no_system32] {
            let env = helper_env(base.clone(), &dirs);
            assert!(!env.iter().any(|(_, v)| v.to_string_lossy().contains("Other")));
        }
    }

    /// N7: the brain's environment is an allow list, not a deny list: an
    /// OpenSSL config or module folder, any *_PROXY, a CA bundle, Node or
    /// Python options and anything else the app does not know stay out.
    /// SystemRoot, windir, SystemDrive and ComSpec come from the system,
    /// not from the inherited values; PATH starts with the system folders
    /// and keeps only the user's absolute drive folders after them (agent
    /// CLIs such as Codex and node.exe are looked up there).
    #[test]
    fn the_child_env_is_an_allow_list() {
        let base: Vec<(OsString, OsString)> = [
            ("OPENSSL_CONF", r"C:\x\openssl.cnf"),
            ("OPENSSL_MODULES", r"C:\x"),
            ("OPENSSL_ENGINES", r"C:\x"),
            ("WS_PROXY", "http://p"),
            ("wss_proxy", "http://p"),
            ("FTP_PROXY", "http://p"),
            ("REQUESTS_CA_BUNDLE", r"C:\x\ca.pem"),
            ("CURL_CA_BUNDLE", r"C:\x\ca.pem"),
            ("NODE_EXTRA_CA_CERTS", r"C:\x\ca.pem"),
            ("NODE_OPTIONS", "--require x"),
            ("PYTHONPATH", r"C:\x"),
            ("PYTHONSTARTUP", r"C:\x\s.py"),
            ("SOMETHING_ELSE", "1"),
            ("SystemRoot", r"D:\evil"),
            ("windir", r"D:\evil"),
            ("ComSpec", r"D:\evil\cmd.exe"),
            ("SystemDrive", "D:"),
            (
                "Path",
                r"C:\Users\u\AppData\Roaming\npm;.;relative\bin;;\\host\share\bin;C:\nvm4w\nodejs",
            ),
            ("TEMP", r"C:\Users\u\AppData\Local\Temp"),
            ("tmp", r"C:\Users\u\AppData\Local\Temp"),
            ("USERPROFILE", r"C:\Users\u"),
            ("APPDATA", r"C:\Users\u\AppData\Roaming"),
            ("LOCALAPPDATA", r"C:\Users\u\AppData\Local"),
            ("ProgramFiles", r"C:\Program Files"),
            ("USERNAME", "u"),
            ("PATHEXT", ".COM;.EXE;.BAT;.CMD"),
            ("CODEX_HOME", r"C:\Users\u\.codex"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        let env = child_env(base.clone(), &[], "tok", &sys());
        let get = |env: &[(OsString, OsString)], name: &str| {
            let hits: Vec<String> = env
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.to_string_lossy().into_owned())
                .collect();
            assert!(hits.len() <= 1, "{name} once: {hits:?}");
            hits.into_iter().next()
        };
        for gone in [
            "OPENSSL_CONF",
            "OPENSSL_MODULES",
            "OPENSSL_ENGINES",
            "WS_PROXY",
            "WSS_PROXY",
            "FTP_PROXY",
            "REQUESTS_CA_BUNDLE",
            "CURL_CA_BUNDLE",
            "NODE_EXTRA_CA_CERTS",
            "NODE_OPTIONS",
            "PYTHONPATH",
            "PYTHONSTARTUP",
            "SOMETHING_ELSE",
        ] {
            assert_eq!(get(&env, gone), None, "{gone} reached the brain");
        }
        assert_eq!(get(&env, "SystemRoot").as_deref(), Some(r"C:\Windows"));
        assert_eq!(get(&env, "windir").as_deref(), Some(r"C:\Windows"));
        assert_eq!(get(&env, "SystemDrive").as_deref(), Some("C:"));
        assert_eq!(get(&env, "ComSpec").as_deref(), Some(r"C:\Windows\system32\cmd.exe"));
        assert_eq!(
            get(&env, "PATH").unwrap(),
            format!(r"{SYS_PATH};C:\Users\u\AppData\Roaming\npm;C:\nvm4w\nodejs")
        );
        for kept in [
            "TEMP",
            "TMP",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "ProgramFiles",
            "USERNAME",
            "PATHEXT",
            "CODEX_HOME",
        ] {
            assert!(get(&env, kept).is_some(), "{kept} kept");
        }
        // The speech-model helper gets the same list, without keys or token.
        let helper = helper_env(base, &sys());
        assert_eq!(get(&helper, "OPENSSL_CONF"), None);
        assert_eq!(get(&helper, "HEFFY_OWNER_TOKEN"), None);
        assert_eq!(get(&helper, "PYTHONUTF8").as_deref(), Some("1"));
        assert_eq!(get(&helper, "ComSpec").as_deref(), Some(r"C:\Windows\system32\cmd.exe"));
    }

    /// S7e: who listens on the brain's port, decided closed: an unreadable
    /// table is not "ours", and a listener on every address is named.
    #[test]
    fn who_listens_is_judged_closed() {
        use heffy_windows::brain::Listener;
        let l = |pid, wildcard| Listener { pid, wildcard };
        let ours = |p: u32| p == 7 || p == 8;
        assert_eq!(judge(Ok(vec![]), &ours), Listen::Nobody);
        assert_eq!(judge(Ok(vec![l(7, false)]), &ours), Listen::Ours);
        assert_eq!(judge(Ok(vec![l(7, false), l(8, false)]), &ours), Listen::Ours);
        assert_eq!(judge(Ok(vec![l(7, true)]), &ours), Listen::Ours);
        assert_eq!(judge(Ok(vec![l(7, false), l(9, false)]), &ours), Listen::Other);
        assert_eq!(
            judge(Ok(vec![l(7, false), l(9, true)]), &ours),
            Listen::OtherOnAllAddresses(9)
        );
        assert_eq!(judge(Ok(vec![l(9, true)]), &ours), Listen::OtherOnAllAddresses(9));
        assert_eq!(judge(Ok(vec![l(9, false), l(10, true)]), &ours), Listen::Other);
        assert!(matches!(
            judge(Err(std::io::Error::other("denied")), &ours),
            Listen::Unknown(_)
        ));
        let line = wildcard_line(8765, 4242, Some("squatter.exe"));
        assert!(
            line.contains("8765") && line.contains("squatter.exe") && line.contains("4242"),
            "{line}"
        );
        assert!(line.contains("every network address"), "{line}");
        assert_ne!(line, foreign_line(8765));
    }

    #[test]
    fn launchers() {
        let l = Launcher::from_path(PathBuf::from("C:\\venv\\Scripts\\python.exe"));
        assert_eq!(l.prefix, ["-B", "-u", "-X", "utf8", "-m", "heffy.cli"]);
        assert!(!l.bundled);
        let l = Launcher::from_path(PathBuf::from("C:\\venv\\Scripts\\heffy.exe"));
        assert!(l.prefix.is_empty());
        assert_eq!(Launcher::bundled(PathBuf::from("python.exe")).prefix[..2], ["-I", "-B"]);

        let root = crate::settings::temp_dir("layout");
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::create_dir_all(root.join("brain").join("python")).unwrap();
        std::fs::write(root.join("brain").join("python").join("python.exe"), b"").unwrap();
        let python = root.join("brain").join("python").join("python.exe");
        let all = |_: &Path| true;
        let found = Launcher::search(&root.join("bin").join("heffy.exe"), false, &all, None);
        assert_eq!(found, Ok(Launcher::bundled(python.clone())));
        // S3: a bundled brain others can change is refused, never passed over
        // for one on PATH.
        let not_brain = |p: &Path| !p.starts_with(root.join("brain"));
        let path = std::env::join_paths([root.join("bin")]).unwrap();
        std::fs::write(root.join("bin").join("heffy.exe"), b"").unwrap();
        let refused =
            Launcher::search(&root.join("bin").join("heffy.exe"), false, &not_brain, Some(&path)).unwrap_err();
        assert!(refused.contains("other users can change"), "{refused}");
        // `brain\` beside the exe only in a developer's debug run.
        let beside = root.join("heffy.exe");
        assert_eq!(
            Launcher::search(&beside, true, &|_| false, None),
            Ok(Launcher::bundled(python.clone()))
        );
        assert_eq!(Launcher::search(&beside, false, &all, None).unwrap_err(), MISSING_BRAIN);
        // PATH: heffy.exe only from a folder nobody else can change.
        let no_bundle = root.join("x").join("bin").join("heffy.exe");
        assert_eq!(
            Launcher::search(&no_bundle, false, &all, Some(&path)),
            Ok(Launcher::cli(root.join("bin").join("heffy.exe")))
        );
        let not_bin = |p: &Path| !p.starts_with(root.join("bin"));
        assert_eq!(
            Launcher::search(&no_bundle, false, &not_bin, Some(&path)).unwrap_err(),
            MISSING_BRAIN
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// R1-1: the update check that gates an install runs the install's own
    /// brain or nothing: never heffy.exe from PATH, never a dev override.
    #[test]
    fn the_install_check_never_falls_back_to_path() {
        let root = crate::settings::temp_dir("strict-brain");
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("bin").join("heffy.exe"), b"").unwrap();
        let exe = root.join("bin").join("heffy.exe");
        let path = std::env::join_paths([root.join("bin")]).unwrap();
        let all = |_: &Path| true;
        // The ordinary search would take the program on PATH ...
        assert_eq!(
            Launcher::search(&exe, false, &all, Some(&path)),
            Ok(Launcher::cli(root.join("bin").join("heffy.exe")))
        );
        // ... the install's own check does not, in any build.
        assert_eq!(Launcher::installed(&exe, &all).unwrap_err(), MISSING_BRAIN);
        // With the brain there, that brain and nothing else.
        let python = root.join("brain").join("python").join("python.exe");
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::write(&python, b"").unwrap();
        assert_eq!(Launcher::installed(&exe, &all), Ok(Launcher::bundled(python)));
        // A brain others can change is refused, not replaced by PATH.
        let not_brain = |p: &Path| !p.starts_with(root.join("brain"));
        assert!(
            Launcher::installed(&exe, &not_brain)
                .unwrap_err()
                .contains("other users can change")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn failures_read_as_one_line() {
        let log = Path::new("brain.log");
        assert_eq!(
            explain(
                "Traceback\nModuleNotFoundError: No module named 'heffy'",
                8765,
                true,
                log
            ),
            "Heffy's built-in files are damaged. Reinstall Heffy."
        );
        assert_eq!(
            explain(
                "OSError: [Errno 10048] error while attempting to bind on address",
                8791,
                false,
                log
            ),
            "Port 8791 is taken by another program. Quit it, or change the address in Settings."
        );
        assert_eq!(
            explain("a\nerror: boom\n\n", 1, false, log),
            "Heffy stopped: error: boom"
        );
        assert_eq!(explain("", 1, false, log), "Heffy did not start. Details: brain.log");
    }

    /// L7: a key split over two lines, cut, or glued to other text is still
    /// redacted; short secrets only whole.
    #[test]
    fn redaction_catches_pieces_of_a_key() {
        let key = "sk-or-v1-0123456789abcdefghijklmnopqrstuvwxyz".to_string();
        let secrets = vec![key.clone(), "short-tok".to_string()];
        let (a, b) = key.split_at(20);
        for (line, leak) in [
            (format!("key={key}!"), key.as_str()),
            (format!("Traceback: ... {a}"), a),
            (format!("{b} more text"), b),
            (format!("\"{}\"", &key[3..30]), &key[3..30]),
            (format!("x{}{}", &key[..15], &key[15..]), key.as_str()),
        ] {
            let r = redact(&line, &secrets);
            assert!(!r.contains(leak) && r.contains("[redacted]"), "{line} -> {r}");
        }
        assert_eq!(redact("a short-tok b", &secrets), "a [redacted] b");
        assert_eq!(
            redact("short-to", &secrets),
            "short-to",
            "a piece of a short secret is not one"
        );
        assert_eq!(redact("nothing here: sk-or-v1-", &secrets), "nothing here: sk-or-v1-");
        assert_eq!(
            redact("ключ 0123456789abcdef и всё", &secrets),
            "ключ sk".replace("sk", "[redacted]") + " и всё"
        );
    }

    /// TASK-WAKE-TEST 7: the brain's wake line (every 5 s while the gate
    /// was open; no audio, no words) reaches brain.log and the kept tail
    /// whole, with the lines around it, and keys stay redacted next to it.
    #[test]
    fn the_wake_diagnostic_line_reaches_the_brain_log_whole() {
        let dir = crate::settings::temp_dir("brainlog-wake");
        let path = dir.join("brain.log");
        let key = "sk-or-v1-0123456789abcdefghijklmnopqrstuvwxyz".to_string();
        let mut sink = LogSink::open(&path, vec![key.clone()]);
        // As wake_listen.py prints it (Hearing.line), the longest form.
        let diag = "wake: level peak -23 dBFS, floor -61, gate at -48, open 2.4 of 5.0 s; best match: en not close (threshold 0.12), ru not close (threshold 0.15)";
        sink.line("brain: listening on 127.0.0.1:8765");
        sink.line(diag);
        sink.line("wake: test the name: heard (none, peak -12 dBFS)");
        sink.line(&format!("provider error: bad key {key}"));
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[1], diag, "{text}");
        assert_eq!(lines[2], "wake: test the name: heard (none, peak -12 dBFS)");
        assert!(!text.contains(&key));
        assert!(sink.tail_text().contains(diag));
    }

    #[test]
    fn the_log_redacts_and_rotates() {
        let dir = crate::settings::temp_dir("brainlog");
        let path = dir.join("brain.log");
        let mut sink = LogSink::open(&path, vec!["secret-value-123".into(), "pw42x".into()]);
        sink.line("note: key secret-value-123 is short, pin pw42x");
        sink.line("--- marker");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("secret-value-123"));
        // S7h: a short secret is redacted too.
        assert!(!text.contains("pw42x"));
        assert_eq!(sink.notes, ["note: key [redacted] is short, pin [redacted]"]);
        assert_eq!(sink.tail_text(), "note: key [redacted] is short, pin [redacted]");
        // One huge line is cut; many long ones rotate the file.
        sink.line(&"y".repeat(1024 * 1024));
        assert!(sink.tail.back().unwrap().len() < MAX_LOG_LINE + 40);
        let big = "x".repeat(7000);
        for _ in 0..800 {
            sink.line(&big);
        }
        assert!(dir.join("brain.1.log").exists());
        assert!(std::fs::metadata(&path).unwrap().len() < LOG_ROTATE_BYTES);
        drop(sink);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_bad_url_or_a_foreign_listener_is_reported() {
        let dir = crate::settings::temp_dir("brainhost-foreign");
        let mut host = BrainHost::new()
            .with_log_path(dir.join("brain.log"))
            .with_launcher(Launcher::cli(PathBuf::from("does-not-exist.exe")));
        let mut s = settings();
        s.brain_url = "ws://example.com:8765/v1/session".into();
        let v = host.ensure(&s, &[]);
        assert_eq!(v.state, BrainState::Failed);

        // A program on the port is never used: ours goes to another port
        // (here it cannot start at all, so it fails with that reason).
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        s.brain_url = format!("ws://127.0.0.1:{port}/v1/session");
        let v = host.ensure(&s, &[("OPENROUTER_API_KEY".into(), "k".repeat(20))]);
        assert_eq!(v.state, BrainState::Failed);
        assert!(v.detail.unwrap_or_default().starts_with("Could not start Heffy"));
        let log = std::fs::read_to_string(dir.join("brain.log")).unwrap_or_default();
        let tried: Vec<&str> = log
            .lines()
            .filter(|l| l.starts_with("--- heffy starts the brain"))
            .collect();
        assert_eq!(tried.len(), 1, "{log}");
        assert!(
            !tried[0].contains(&format!("--port {port} ")),
            "not on the taken port: {}",
            tried[0]
        );
        assert!(host.owner().is_none(), "no owner proof for a brain we did not start");
        // S7e: a program on every address is named in the move line.
        assert!(moved_line(port, Some("python.exe"), 50123).starts_with(&format!(
            "Port {port} is used by python.exe, so my brain runs on port 50123"
        )));
        assert!(moved_line(port, None, 50123).contains("used by another program"));

        s.auto_start_brain = false;
        assert_eq!(
            host.ensure(&s, &[]).state,
            BrainState::Ready,
            "the user's own brain, by choice"
        );
        drop(listener);
        assert_eq!(host.ensure(&s, &[]).state, BrainState::Failed);

        s.auto_start_brain = true;
        let v = host.ensure(&s, &[]);
        assert_eq!(
            v.detail.as_deref(),
            Some("Heffy has no OpenRouter key yet. Connect a model to start.")
        );
        let v = host.ensure(&s, &[("OPENROUTER_API_KEY".into(), "k".repeat(20))]);
        assert_eq!(v.state, BrainState::Failed);
        assert!(v.detail.unwrap().starts_with("Could not start Heffy"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Spawns real processes: a stand-in brain (a Python script) for the
/// environment and lifetime checks, and the real brain when
/// `HEFFY_BRAIN_E2E=1`.
#[cfg(all(test, windows))]
mod process_tests {
    use super::*;
    use heffy_client_core::transport::{Incoming, Transport, WsTransport};
    use serde_json::{Value, json};

    /// A Python to run the stand-in brain: `HEFFY_PYTHON` (make
    /// test-clients sets it) or the dev venv. None: the test is skipped.
    fn python() -> Option<PathBuf> {
        std::env::var_os("HEFFY_PYTHON")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from("C:\\ft\\venv\\Scripts\\python.exe")))
            .filter(|p| p.is_file())
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn wait_until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while !f() {
            assert!(Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    const STAND_IN: &str = r#"
import json, os, socket, sys, pathlib
args = sys.argv[1:]
port = int(args[args.index("--port") + 1])
names = sorted(os.environ)
report = {
    "args": args,
    "names": names,
    "store_key": os.environ.get("OPENROUTER_API_KEY") == "store-value-0123456789",
    "app_keys": os.environ.get("HEFFY_APP_KEYS"),
    "token_len": len(os.environ.get("HEFFY_OWNER_TOKEN", "")),
    "pid": os.getpid(),
}
out = pathlib.Path(__file__).with_name("report-%d.json" % port)
out.write_text(json.dumps(report))
print("note: stand-in brain on port %d" % port, flush=True)
print("it echoes %s to test the log" % os.environ.get("OPENROUTER_API_KEY"), flush=True)
s = socket.socket()
s.bind(("127.0.0.1", port))
s.listen()
sys.stdin.buffer.read()
"#;

    /// The stand-in brain, listening only after `secs` (a slow first start).
    fn slow_stand_in(secs: f64) -> String {
        format!("import time\ntime.sleep({secs})\n{STAND_IN}")
    }

    fn host_with(dir: &Path, script: &str, python: PathBuf, wait: u64) -> BrainHost {
        let path = dir.join(format!("brain-{}.py", script.len()));
        std::fs::write(&path, script).unwrap();
        let launcher = Launcher {
            program: python,
            prefix: vec!["-u".into(), path.display().to_string()],
            bundled: false,
        };
        BrainHost::new()
            .with_launcher(launcher)
            .with_log_path(dir.join("brain.log"))
            .with_start_wait(Duration::from_secs(wait))
    }

    fn port_of(url: &str) -> u16 {
        heffy_client_core::transport::loopback_addr(url).unwrap().port()
    }

    /// The (client, server) ends of a fresh connection to `port`.
    fn connect(port: u16) -> (std::net::TcpStream, (SocketAddr, SocketAddr)) {
        let c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let ends = (c.local_addr().unwrap(), c.peer_addr().unwrap());
        (c, ends)
    }

    /// Ports the brain was started on, from brain.log.
    fn started_ports(log: &Path) -> Vec<u16> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("--- heffy starts the brain"))
            .filter_map(|l| l.split("--port ").nth(1)?.split_whitespace().next()?.parse().ok())
            .collect()
    }

    /// L1, poc_port_hijack.py's race: a local program takes the port while
    /// our brain still loads. That program never gets a session or a proof;
    /// our brain moves to another free loopback port for this run, and the
    /// proof goes only to a connection whose far end is our brain there.
    #[test]
    fn a_listener_that_is_not_our_brain_is_never_used_and_ours_moves() {
        let Some(python) = python() else {
            eprintln!("skipped: no Python (set HEFFY_PYTHON)");
            return;
        };
        let dir = crate::settings::temp_dir("hijack");
        let mut host = host_with(&dir, &slow_stand_in(1.5), python, 20);
        let port = free_port();
        let s = Settings {
            brain_url: format!("ws://127.0.0.1:{port}/v1/session"),
            provider: "fake:demo".into(),
            ..Default::default()
        };
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let squatter = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let l = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
            let _ = rx.recv();
            drop(l);
        });
        let view = host.ensure(&s, &[]);
        assert_eq!(view.state, BrainState::Ready, "{view:?}");
        let url = host.url().expect("ours runs");
        let now = port_of(&url);
        assert_ne!(now, port, "not on the taken port");
        let line = view.detail.clone().unwrap_or_default();
        assert!(
            line.starts_with(&format!("Port {port} is used by "))
                && line.ends_with(&format!("so my brain runs on port {now} this time.")),
            "{line}"
        );
        assert_eq!(started_ports(&dir.join("brain.log")), vec![port, now]);
        // The squatter's connection gets no proof, ours does.
        let (_a, theirs) = connect(port);
        assert!(
            host.owner_for(Some(theirs)).is_none(),
            "never a proof for the program on {port}"
        );
        let (_b, ours) = connect(now);
        assert!(host.owner_for(Some(ours)).is_some(), "a proof for our brain on {now}");
        tx.send(()).unwrap();
        squatter.join().unwrap();
        host.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The owner's run of 0.2.1: another project's server holds the port
    /// from the start. Heffy starts its brain on another port, says so, and
    /// keeps it there while that server comes and goes; Settings keep the
    /// old URL. The next start after the port is free uses it again.
    #[test]
    fn a_taken_port_moves_the_brain_for_this_run_and_the_other_program_may_come_and_go() {
        let Some(python) = python() else {
            eprintln!("skipped: no Python (set HEFFY_PYTHON)");
            return;
        };
        let dir = crate::settings::temp_dir("moved");
        let mut host = host_with(&dir, STAND_IN, python, 30);
        let other = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let port = other.local_addr().unwrap().port();
        let s = Settings {
            brain_url: format!("ws://127.0.0.1:{port}/v1/session"),
            provider: "fake:demo".into(),
            ..Default::default()
        };
        let view = host.ensure(&s, &[]);
        assert_eq!(view.state, BrainState::Ready, "{view:?}");
        let now = port_of(&host.url().unwrap());
        assert_ne!(now, port);
        let me = process_name(std::process::id()).unwrap_or_default();
        assert_eq!(view.detail.as_deref(), Some(moved_line(port, Some(&me), now).as_str()));
        assert_eq!(host.moved(), view.detail);
        assert_eq!(
            s.brain_url,
            format!("ws://127.0.0.1:{port}/v1/session"),
            "Settings keep their URL"
        );
        // The other program quits: ours stays where it runs.
        drop(other);
        let again = host.ensure(&s, &[]);
        assert_eq!((again.state, port_of(&host.url().unwrap())), (BrainState::Ready, now));
        // It comes back: still ours, still there, and it gets nothing.
        let back = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let back_port = back.local_addr().unwrap().port();
        assert_eq!(host.ensure(&s, &[]).state, BrainState::Ready);
        assert_eq!(port_of(&host.url().unwrap()), now);
        let (_c, ends) = connect(back_port);
        assert!(host.owner_for(Some(ends)).is_none());
        drop(back);
        // A new start (another model) with the port free: the port in Settings.
        host.stop();
        let view = host.ensure(&s, &[]);
        assert_eq!(view.state, BrainState::Ready);
        assert_eq!(port_of(&host.url().unwrap()), port);
        assert_eq!((view.detail, host.moved()), (None, None));
        host.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two Heffy instances (two Windows sessions of one user, or a second
    /// copy that got past the single-instance check): the second finds the
    /// first one's brain on the port, which is not its own, and runs its own
    /// on another. Each proves itself only to its own brain.
    #[test]
    fn two_heffys_each_talk_only_to_their_own_brain() {
        let Some(python) = python() else {
            eprintln!("skipped: no Python (set HEFFY_PYTHON)");
            return;
        };
        let dir = crate::settings::temp_dir("two-heffys");
        let (da, db) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&da).unwrap();
        std::fs::create_dir_all(&db).unwrap();
        let mut a = host_with(&da, STAND_IN, python.clone(), 30);
        let mut b = host_with(&db, STAND_IN, python, 30);
        let port = free_port();
        let s = Settings {
            brain_url: format!("ws://127.0.0.1:{port}/v1/session"),
            provider: "fake:demo".into(),
            ..Default::default()
        };
        assert_eq!(a.ensure(&s, &[]).state, BrainState::Ready);
        assert_eq!(port_of(&a.url().unwrap()), port);
        let vb = b.ensure(&s, &[]);
        assert_eq!(vb.state, BrainState::Ready, "{vb:?}");
        let pb = port_of(&b.url().unwrap());
        assert_ne!(pb, port);
        assert!(
            vb.detail.unwrap_or_default().contains("python"),
            "names the first one's brain"
        );
        let (_x, to_a) = connect(port);
        let (_y, to_b) = connect(pb);
        assert!(a.owner_for(Some(to_a)).is_some() && b.owner_for(Some(to_b)).is_some());
        assert!(a.owner_for(Some(to_b)).is_none() && b.owner_for(Some(to_a)).is_none());
        a.stop();
        b.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A program that takes the new port between the choice and our
    /// brain's start: the brain moves once more. One that takes every port
    /// the brain is given: it gives up after MOVE_TRIES and says so.
    #[test]
    fn a_program_that_takes_the_new_port_moves_the_brain_again_but_not_forever() {
        let Some(python) = python() else {
            eprintln!("skipped: no Python (set HEFFY_PYTHON)");
            return;
        };
        for greedy in [false, true] {
            let dir = crate::settings::temp_dir(if greedy { "greedy" } else { "race" });
            let log = dir.join("brain.log");
            let mut host = host_with(&dir, &slow_stand_in(1.5), python.clone(), 20);
            let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = held.local_addr().unwrap().port();
            let s = Settings {
                brain_url: format!("ws://127.0.0.1:{port}/v1/session"),
                provider: "fake:demo".into(),
                ..Default::default()
            };
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (st, lg) = (stop.clone(), log.clone());
            // Takes the port of each start it reads in brain.log (only the
            // first unless greedy), before the slow stand-in listens.
            let squatter = std::thread::spawn(move || {
                let mut taken = Vec::new();
                while !st.load(std::sync::atomic::Ordering::Relaxed) {
                    for p in started_ports(&lg) {
                        if (greedy || taken.is_empty()) && !taken.iter().any(|(q, _)| *q == p) {
                            if let Ok(l) = std::net::TcpListener::bind(("127.0.0.1", p)) {
                                taken.push((p, l));
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                taken
            });
            let view = host.ensure(&s, &[]);
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let taken = squatter.join().unwrap(); // its listeners stay open until the end
            let starts = started_ports(&log);
            assert!(!starts.contains(&port), "never started on the held port");
            if greedy {
                assert_eq!(view.state, BrainState::Foreign, "{view:?}");
                assert_eq!(starts.len(), MOVE_TRIES, "bounded: {starts:?}");
                assert!(host.url().is_none() && host.owner().is_none());
            } else {
                assert_eq!(view.state, BrainState::Ready, "{view:?}");
                assert_eq!(taken.len(), 1);
                assert_eq!(starts.len(), 2, "{starts:?}");
                assert_eq!(port_of(&host.url().unwrap()), starts[1]);
                let (_c, ends) = connect(starts[0]);
                assert!(
                    host.owner_for(Some(ends)).is_none(),
                    "the program on the first new port gets nothing"
                );
            }
            host.stop();
            drop(held);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// S5: the proof goes only to a listener that is our brain. The driver
    /// asks for a proof on every (re)connect, after the socket is open: a
    /// program that took the port meanwhile (here: the wildcard address next
    /// to our brain's loopback one) gets none.
    #[test]
    fn the_owner_proof_goes_only_to_our_listener() {
        let Some(python) = python() else {
            eprintln!("skipped: no Python (set HEFFY_PYTHON)");
            return;
        };
        let dir = crate::settings::temp_dir("proofgate");
        let script = dir.join("brain.py");
        std::fs::write(&script, STAND_IN).unwrap();
        let launcher = Launcher {
            program: python,
            prefix: vec!["-u".into(), script.display().to_string()],
            bundled: false,
        };
        let mut host = BrainHost::new()
            .with_launcher(launcher)
            .with_log_path(dir.join("brain.log"))
            .with_start_wait(Duration::from_secs(30));
        let port = free_port();
        let s = Settings {
            brain_url: format!("ws://127.0.0.1:{port}/v1/session"),
            ..Default::default()
        };
        let keys = vec![("OPENROUTER_API_KEY".to_string(), "store-value-0123456789".to_string())];
        assert_eq!(host.ensure(&s, &keys).state, BrainState::Ready);
        assert!(host.owner().is_some(), "ours listens: a proof");
        match std::net::TcpListener::bind(("0.0.0.0", port)) {
            Ok(squatter) => {
                assert!(host.owner().is_none(), "another process listens too: no proof");
                drop(squatter);
                assert!(host.owner().is_some(), "ours alone again");
            }
            Err(e) => eprintln!("the wildcard bind was refused ({e}); that part is skipped"),
        }
        host.stop();
        assert!(host.owner().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// S7e: when the TCP table cannot be read the host does not trust the
    /// port: it waits until the start deadline, then stops the brain.
    #[test]
    fn an_unreadable_tcp_table_never_makes_the_brain_ready() {
        let Some(python) = python() else {
            eprintln!("skipped: no Python (set HEFFY_PYTHON)");
            return;
        };
        let dir = crate::settings::temp_dir("notable");
        let script = dir.join("brain.py");
        std::fs::write(&script, STAND_IN).unwrap();
        let launcher = Launcher {
            program: python,
            prefix: vec!["-u".into(), script.display().to_string()],
            bundled: false,
        };
        let mut host = BrainHost::new()
            .with_launcher(launcher)
            .with_log_path(dir.join("brain.log"))
            .with_start_wait(Duration::from_secs(4))
            .with_listeners(|_| Err(std::io::Error::other("access denied")));
        let port = free_port();
        let s = Settings {
            brain_url: format!("ws://127.0.0.1:{port}/v1/session"),
            ..Default::default()
        };
        let keys = vec![("OPENROUTER_API_KEY".to_string(), "store-value-0123456789".to_string())];
        let view = host.ensure(&s, &keys);
        assert_eq!(view.state, BrainState::Failed, "{view:?}");
        assert!(
            view.detail.as_deref().unwrap_or("").contains("could not check"),
            "{view:?}"
        );
        assert!(host.owner().is_none());
        assert!(
            !listening(SocketAddr::from(([127, 0, 0, 1], port))),
            "the brain was stopped"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn path_and_brain_cmd_are_not_taken_from_anywhere() {
        let dir = crate::settings::temp_dir("pathsearch");
        std::fs::write(dir.join("heffy.exe"), b"").unwrap();
        let abs = std::env::join_paths([dir.as_os_str()]).unwrap();
        let all = |_: &Path| true;
        assert_eq!(find_in(&abs, "heffy.exe", &all), Some(dir.join("heffy.exe")));
        assert_eq!(
            find_in(&abs, "heffy.exe", &|p: &Path| p != dir.as_path()),
            None,
            "untrusted folder"
        );
        // Empty and relative entries mean the current folder: skipped. The
        // relative one here names the folder from this test's own folder.
        let cwd = std::env::current_dir().unwrap();
        if let Ok(rel) = dir.strip_prefix(&cwd) {
            assert_eq!(find_in(&std::env::join_paths([rel]).unwrap(), "heffy.exe", &all), None);
        }
        assert!(
            std::env::split_paths(&OsString::from(";.;bin;;")).all(|d| d.as_os_str().is_empty() || !d.is_absolute())
        );
        assert_eq!(find_in(&OsString::from(";.;bin;;"), "heffy.exe", &all), None);
        // HEFFY_BRAIN_CMD only with HEFFY_DEV=1, and only in a debug
        // build: a release build never takes the brain from the environment (S4a).
        let cmd = Some(OsString::from("C:\\evil\\python.exe"));
        assert_eq!(dev_brain_cmd(true, None, cmd.clone()), None);
        assert_eq!(dev_brain_cmd(true, Some("0".into()), cmd.clone()), None);
        assert_eq!(
            dev_brain_cmd(true, Some("1".into()), cmd.clone()),
            Some(PathBuf::from("C:\\evil\\python.exe"))
        );
        assert_eq!(dev_brain_cmd(false, Some("1".into()), cmd), None, "release: ignored");
        assert_eq!(dev_brain_cmd(true, Some("1".into()), Some(OsString::new())), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn the_stand_in_brain_gets_only_our_env_restarts_on_change_and_dies_with_the_host() {
        let Some(python) = python() else {
            eprintln!("skipped: no Python (set HEFFY_PYTHON)");
            return;
        };
        let dir = crate::settings::temp_dir("standin");
        let script = dir.join("brain.py");
        std::fs::write(&script, STAND_IN).unwrap();
        let launcher = Launcher {
            program: python,
            prefix: vec!["-u".into(), script.display().to_string()],
            bundled: false,
        };
        let mut base: Vec<(OsString, OsString)> = std::env::vars_os().collect();
        base.push(("FOO_API_KEY".into(), "inherited-dummy".into()));
        base.push(("OPENROUTER_API_KEY".into(), "inherited-dummy-2".into()));
        base.push(("HEFFY_SOMETHING".into(), "1".into()));
        let log = dir.join("logs").join("brain.log");
        let mut host = BrainHost::new()
            .with_launcher(launcher)
            .with_log_path(log.clone())
            .with_base_env(base)
            .with_start_wait(Duration::from_secs(30));
        let port = free_port();
        let mut s = Settings {
            brain_url: format!("ws://127.0.0.1:{port}/v1/session"),
            ..Default::default()
        };
        let keys = vec![("OPENROUTER_API_KEY".to_string(), "store-value-0123456789".to_string())];

        let mut reports = 0;
        let view = host.ensure_with_progress(&s, &keys, &mut |v| {
            assert_eq!(v.state, BrainState::Starting);
            reports += 1;
        });
        assert_eq!(
            view,
            BrainView {
                state: BrainState::Ready,
                detail: None
            }
        );
        assert!(reports >= 1);
        assert!(host.owner().is_some());
        // Its turn on a busy processor comes before background work.
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Threading::{GetPriorityClass, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
            // SAFETY: a handle of a running child, closed right after the read.
            unsafe {
                let brain = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, host.pid().unwrap()).unwrap();
                assert_eq!(GetPriorityClass(brain), ABOVE_NORMAL_PRIORITY_CLASS);
                CloseHandle(brain).unwrap();
            }
        }
        // The listener is ready before it reads any application messages.
        // Checking the established connection must not require session.create.
        let socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let pair = (socket.local_addr().unwrap(), socket.peer_addr().unwrap());
        assert!(host.owner_for(Some(pair)).is_some());
        assert!(host.owner_for(None).is_none());
        drop(socket);
        let report: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(format!("report-{port}.json"))).unwrap()).unwrap();
        let names: Vec<&str> = report["names"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        assert!(!names.contains(&"FOO_API_KEY"), "inherited key dropped: {names:?}");
        assert!(!names.contains(&"HEFFY_SOMETHING"));
        assert!(names.contains(&"OPENROUTER_API_KEY"));
        assert_eq!(report["store_key"], true, "the store's key, not the inherited one");
        assert_eq!(report["app_keys"], "OPENROUTER_API_KEY");
        assert_eq!(report["token_len"], 64);
        for n in ["HEFFY_EXIT_WITH_APP", "PYTHONUNBUFFERED", "PYTHONUTF8"] {
            assert!(names.contains(&n), "{n}");
        }
        let args: Vec<&str> = report["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        assert_eq!(&args[..2], ["serve", "--host"]);
        assert!(args.windows(2).any(|w| w == ["--decider", "local"]));
        wait_until("the note", 5, || !host.notes().is_empty());
        assert_eq!(host.notes(), [format!("note: stand-in brain on port {port}")]);

        // Same settings and keys: the same brain.
        let pid = host.pid().unwrap();
        assert_eq!(host.ensure(&s, &keys).state, BrainState::Ready);
        assert_eq!(host.pid(), Some(pid));
        // A changed key restarts it; the old one is gone.
        let keys2 = vec![("OPENROUTER_API_KEY".to_string(), "store-value-other-key".to_string())];
        assert_eq!(host.ensure(&s, &keys2).state, BrainState::Ready);
        assert_ne!(host.pid(), Some(pid));
        // A changed model restarts it too.
        let pid2 = host.pid().unwrap();
        s.provider = "openrouter:openai/gpt-5.5".into();
        assert_eq!(host.ensure(&s, &keys2).state, BrainState::Ready);
        assert_ne!(host.pid(), Some(pid2));

        let text = std::fs::read_to_string(&log).unwrap();
        assert!(
            !text.contains("store-value-0123456789") && !text.contains("store-value-other-key"),
            "key values never reach the log"
        );
        assert!(text.contains("it echoes [redacted] to test the log"));
        assert!(text.contains("keys: OPENROUTER_API_KEY"));

        // Dropping the host ends the brain: the port closes.
        let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
        assert!(listening(addr));
        drop(host);
        wait_until("the brain to stop", 10, || !listening(addr));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_brain_that_exits_says_why() {
        let Some(python) = python() else { return };
        let dir = crate::settings::temp_dir("standin-exit");
        let script = dir.join("brain.py");
        std::fs::write(&script, "import sys\nprint('Traceback', flush=True)\nprint(\"ModuleNotFoundError: No module named 'heffy'\", file=sys.stderr, flush=True)\nsys.exit(1)\n").unwrap();
        let mut host = BrainHost::new()
            .with_launcher(Launcher {
                program: python,
                prefix: vec!["-u".into(), script.display().to_string()],
                bundled: false,
            })
            .with_log_path(dir.join("brain.log"));
        let s = Settings {
            brain_url: format!("ws://127.0.0.1:{}/v1/session", free_port()),
            ..Default::default()
        };
        let v = host.ensure(&s, &[("OPENROUTER_API_KEY".into(), "k".repeat(20))]);
        assert_eq!(v.state, BrainState::Failed);
        assert_eq!(
            v.detail.as_deref(),
            Some("Heffy's Python setup is incomplete. In the source folder, run: pip install -e .")
        );
        assert!(!host.is_ours());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn session_create(owner: Option<(&str, &str)>) -> String {
        let mut data = json!({
            "client": "heffy-app/0.2",
            "displays": [{"id": 0, "width_pt": 1920.0, "height_pt": 1080.0, "scale": 1.0, "origin": [0.0, 0.0]}],
            "modes": ["dry-run"],
            "mode": "dry-run",
            "input_backend": "dry-run",
            "capabilities": [],
            "platform": "windows",
        });
        if let Some((nonce, proof)) = owner {
            data["owner_nonce"] = json!(nonce);
            data["owner_proof"] = json!(proof);
        }
        heffy_protocol::encode("session.create", None, 0.0, 1, &data)
    }

    /// The first `session.created` data, or None when the brain closed.
    fn created(t: &mut WsTransport) -> Option<Value> {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            match t.recv(Duration::from_secs(1)) {
                Ok(Some(Incoming::Text(text))) => {
                    let v: Value = serde_json::from_str(&text).unwrap();
                    if v["type"] == "session.created" {
                        return Some(v["data"].clone());
                    }
                }
                Ok(Some(Incoming::Closed)) | Err(_) => return None,
                _ => {}
            }
        }
        panic!("no answer to session.create");
    }

    /// The real brain from the dev venv, with the OpenRouter key from a
    /// throwaway Credential Manager service. `HEFFY_BRAIN_E2E=1`.
    #[test]
    fn e2e_real_brain_proves_it_is_ours() {
        if std::env::var("HEFFY_BRAIN_E2E").as_deref() != Ok("1") {
            eprintln!("skipped: set HEFFY_BRAIN_E2E=1");
            return;
        }
        let real_key = std::env::var("OPENROUTER_API_KEY").expect("OPENROUTER_API_KEY for the e2e test");
        let python = std::env::var_os("HEFFY_E2E_PYTHON")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\ft\\venv\\Scripts\\python.exe"));
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let store = KeyStore::with_service(&format!("dev.heffy.test-e2e-{nonce}"));
        store.set("OPENROUTER_API_KEY", &real_key).unwrap();

        let dir = crate::settings::temp_dir("e2e");
        let log = dir.join("brain.log");
        let mut base: Vec<(OsString, OsString)> = std::env::vars_os().collect();
        base.push(("FOO_API_KEY".into(), "inherited-dummy".into()));
        let mut host = BrainHost::new()
            .with_launcher(Launcher::dev_python(python))
            .with_log_path(log.clone())
            .with_base_env(base);
        let port: u16 = std::env::var("HEFFY_E2E_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(8791);
        let s = Settings {
            brain_url: format!("ws://127.0.0.1:{port}/v1/session"),
            ..Default::default()
        };
        let keys = brain_keys(&s, &store);
        let _ = store.delete("OPENROUTER_API_KEY");
        assert_eq!(
            keys.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            ["OPENROUTER_API_KEY"]
        );

        let started = Instant::now();
        let view = host.ensure(&s, &keys);
        assert_eq!(
            view,
            BrainView {
                state: BrainState::Ready,
                detail: None
            },
            "log: {}",
            log.display()
        );
        eprintln!("brain ready in {:.1} s", started.elapsed().as_secs_f64());

        // Our session: the brain answers with the proof only it can make.
        let auth = host.owner().unwrap();
        let mut t = WsTransport::connect(&s.brain_url, Duration::from_secs(5)).unwrap();
        t.send_text(session_create(Some((&auth.nonce, &auth.app_proof))))
            .unwrap();
        let data = created(&mut t).expect("session.created for the owner");
        assert!(
            auth.brain_proved(data["owner_proof"].as_str()),
            "the brain proved the owner token"
        );
        assert_eq!(data["provider"], "openrouter:google/gemini-3.1-flash-lite");
        drop(t);

        // Replaying the same nonce, a wrong proof, or none: no session.
        for owner in [
            Some((auth.nonce.as_str(), auth.app_proof.as_str())),
            Some((auth.nonce.as_str(), "00")),
            None,
        ] {
            let mut t = WsTransport::connect(&s.brain_url, Duration::from_secs(5)).unwrap();
            t.send_text(session_create(owner)).unwrap();
            assert!(created(&mut t).is_none(), "refused");
        }

        // The brain saw its key as one from the app (HEFFY_APP_KEYS), and
        // the log never holds a key value.
        let notes = host.notes().join("\n");
        assert!(!notes.contains("OPENROUTER_API_KEY, which is not"), "{notes}");
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(!text.contains(&real_key), "the key is not in the log");

        let pid = host.pid().unwrap();
        let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
        drop(host);
        wait_until("the brain to stop", 15, || !listening(addr));
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .unwrap();
        assert!(
            !String::from_utf8_lossy(&out.stdout).contains(&pid.to_string()),
            "process {pid} is gone"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
