//! `heffy --self-test [--out FILE] [--timeout SECS]` (every build) and
//! `heffy --headless-test --script FILE [--out FILE] [--brain URL]
//! [--no-brain] [--fake] [--timeout SECS]` (debug builds only): the
//! controller with the real brain host and sessions, but no windows.
//!
//! Both keep keys and the protected settings in memory and every file in a
//! fresh folder of their own under `%TEMP%`. They never read or write the
//! person's settings, History, memory or Credential Manager, so no command
//! line can change what the app does next time it starts: a scripted test
//! once left a person's own app on the scripted model.
//!
//! The self-test is the one thing a release build runs without windows
//! (U3-1): fixed steps (the bundled brain with a scripted model, connect,
//! stay up), the fake screen and input. `check-msi.ps1` runs it on the
//! installed app.
//!
//! The rest of this comment is the debug-only script runner. The microphone is a scripted one
//! fed from WAV files or tones; speech is silent. Every AppView change,
//! overlay command, UI effect and session event is one JSON line on stdout
//! and in `--out` (default `%TEMP%\heffy-headless.jsonl`). Exits 0 when
//! every step passed.
//!
//! The script is a JSON array of steps:
//!
//! ```json
//! [
//!   {"save_key_from_env": "OPENROUTER_API_KEY"},
//!   {"settings": {"brain_url": "ws://127.0.0.1:8795/v1/session", "stt": "fake:search"}},
//!   {"action": {"type": "accept_disclosure"}},
//!   {"wait": {"connected": true, "timeout": 90}},
//!   {"action": {"type": "ask", "text": "scroll down"}},
//!   {"wait": {"event": "task:done", "timeout": 60}},
//!   {"action": {"type": "talk_down"}},
//!   {"feed": {"tone": 1.0}},
//!   {"action": {"type": "talk_up"}},
//!   {"wait": {"event": "task:", "contains": "search", "timeout": 60}},
//!   {"wait": {"history": "done"}},
//!   {"sleep": 1.0},
//!   {"action": {"type": "delete_key", "env": "OPENROUTER_API_KEY"}}
//! ]
//! ```
//!
//! `feed` also takes `{"wav": "path"}` or `{"silence": seconds}`. A key value
//! read by `save_key_from_env` is never printed. `{"sound": "playing"}` (or
//! "silent", "unknown") sets what the output meter reports from then on
//! (S17): the scripted microphone hears no speakers, so it starts "silent".

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::applog::{self, log};
use super::ports::*;
use super::state::{Conn, Controller, Effect};
use super::{Silent, Store, parse_options, platform, ports_in, session};
use crate::contracts::{CHUNK_BYTES, CapturedAudio, KEY_ENVS, KeyStatus, MicSource, Settings, UiAction};

type ChunkFn = Box<dyn FnMut(CapturedAudio) + Send>;
type LevelFn = Box<dyn FnMut(f32) + Send>;

/// The output meter as the script sets it: a steady peak, or no readings.
#[derive(Clone)]
pub struct ScriptSound(Arc<Mutex<Option<f32>>>);

impl Default for ScriptSound {
    fn default() -> Self {
        ScriptSound(Arc::new(Mutex::new(Some(0.0))))
    }
}

impl super::wakesound::SoundMeter for ScriptSound {
    fn start(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn stop(&mut self) {}
    fn readings(&self, since: Instant) -> Option<Vec<(Instant, f32)>> {
        let peak = (*lock(&self.0))?;
        let now = Instant::now();
        let mut t = since;
        let mut out = Vec::new();
        while t <= now {
            out.push((t, peak));
            t += Duration::from_millis(25);
        }
        out.push((now, peak));
        Some(out)
    }
}

/// A microphone whose audio the script provides.
#[derive(Clone, Default)]
pub struct ScriptMic {
    open: Arc<Mutex<Option<(ChunkFn, LevelFn)>>>,
}

impl MicSource for ScriptMic {
    fn start(&mut self, _device: Option<&str>, on_chunk: ChunkFn, on_level: LevelFn) -> Result<(), String> {
        *lock(&self.open) = Some((on_chunk, on_level));
        Ok(())
    }
    fn stop(&mut self) -> Result<(), String> {
        *lock(&self.open) = None;
        Ok(())
    }
}

impl ScriptMic {
    /// Delivers one 40 ms chunk; false when the mic is not open.
    pub fn feed_chunk(&self, chunk: &[u8]) -> bool {
        let mut g = lock(&self.open);
        let Some((on_chunk, on_level)) = g.as_mut() else {
            return false;
        };
        let samples: Vec<i16> = chunk
            .chunks_exact(2)
            .map(|p| i16::from_le_bytes([p[0], p[1]]))
            .collect();
        on_level(crate::audio::level::level(&samples));
        let now = Instant::now();
        let dur = Duration::from_secs_f64((chunk.len() / 2) as f64 / crate::contracts::AUDIO_RATE as f64);
        let from = now.checked_sub(dur).unwrap_or(now);
        on_chunk(CapturedAudio::new(chunk.to_vec(), from, now));
        true
    }
}

fn pcm_bytes(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

fn wav_pcm(path: &str) -> Result<Vec<u8>, String> {
    use crate::audio::convert::{Converter, parse_wav};
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let (fmt, data) = parse_wav(&bytes)?;
    let mut c = Converter::new(fmt, crate::contracts::AUDIO_RATE)?;
    let mut out = Vec::new();
    c.push(data, &mut out);
    c.finish(&mut out);
    Ok(pcm_bytes(&out))
}

struct Out {
    file: Option<File>,
    start: Instant,
}

impl Out {
    fn line(&mut self, mut v: Value) {
        if let Value::Object(o) = &mut v {
            o.insert(
                "t".into(),
                json!((self.start.elapsed().as_secs_f64() * 1000.0).round() / 1000.0),
            );
        }
        let s = v.to_string();
        println!("{s}");
        if let Some(f) = self.file.as_mut() {
            let _ = writeln!(f, "{s}");
        }
    }
}

struct Runner {
    ctl: Controller,
    wake_rx: std::sync::mpsc::Receiver<()>,
    out: Out,
    seen: Vec<String>,
    mic: ScriptMic,
    sound: ScriptSound,
    actions: std::sync::mpsc::Sender<UiAction>,
    /// Where this controller keeps History.
    local_dir: PathBuf,
}

impl Runner {
    fn pump_once(&mut self, wait: Duration) {
        let _ = self.wake_rx.recv_timeout(wait);
        while self.wake_rx.try_recv().is_ok() {}
        self.ctl.tick();
        for e in self.ctl.take_effects() {
            let v = match e {
                Effect::Render(view) => json!({"kind": "view", "view": view}),
                Effect::Overlay(cmd) => json!({"kind": "overlay", "cmd": cmd}),
                Effect::SetShortcuts { talk, open } => {
                    json!({"kind": "ui", "effect": "set_shortcuts", "talk": talk, "open": open})
                }
                Effect::Notify { title, body } => {
                    json!({"kind": "ui", "effect": "notify", "title": title, "body": body})
                }
                other => json!({"kind": "ui", "effect": format!("{other:?}").to_lowercase()}),
            };
            self.out.line(v);
        }
        for ev in self.ctl.take_trace() {
            self.out.line(json!({"kind": "event", "event": ev}));
            self.seen.push(ev);
        }
    }

    fn pump(&mut self, d: Duration) {
        let end = Instant::now() + d;
        while Instant::now() < end {
            self.pump_once(Duration::from_millis(50).min(end.saturating_duration_since(Instant::now())));
        }
    }

    fn step(&mut self, step: &Value) -> Result<(), String> {
        let obj = step.as_object().ok_or("a step must be an object")?;
        if let Some(a) = obj.get("action") {
            let action: UiAction = serde_json::from_value(a.clone()).map_err(|e| format!("bad action: {e}"))?;
            let _ = self.actions.send(action);
            self.pump_once(Duration::ZERO);
        } else if let Some(partial) = obj.get("settings") {
            let mut base = serde_json::to_value(self.ctl.settings()).map_err(|e| e.to_string())?;
            if let (Value::Object(b), Value::Object(p)) = (&mut base, partial) {
                for (k, v) in p {
                    b.insert(k.clone(), v.clone());
                }
            }
            let settings: Settings = serde_json::from_value(base).map_err(|e| format!("bad settings: {e}"))?;
            let _ = self.actions.send(UiAction::SaveSettings { settings });
            self.pump_once(Duration::ZERO);
        } else if let Some(name) = obj.get("save_key_from_env").and_then(Value::as_str) {
            if !keys_from_env_allowed(cfg!(debug_assertions)) {
                return Err("save_key_from_env works in a debug build only".into());
            }
            let value = std::env::var(name).map_err(|_| format!("{name} is not set in the environment"))?;
            let _ = self.actions.send(UiAction::SaveKey {
                env: name.into(),
                value: value.into(),
            });
            self.pump_once(Duration::ZERO);
        } else if let Some(f) = obj.get("feed") {
            let pcm = if let Some(p) = f.get("wav").and_then(Value::as_str) {
                wav_pcm(p)?
            } else if let Some(s) = f.get("tone").and_then(Value::as_f64) {
                pcm_bytes(&crate::audio::pcm::tone(220.0, s, 0.3))
            } else if let Some(s) = f.get("silence").and_then(Value::as_f64) {
                vec![0u8; (s * f64::from(crate::contracts::AUDIO_RATE)) as usize * 2]
            } else {
                return Err("feed needs wav, tone or silence".into());
            };
            let n = pcm.len().div_ceil(CHUNK_BYTES);
            for chunk in pcm.chunks(CHUNK_BYTES) {
                if !self.mic.feed_chunk(chunk) {
                    return Err("feed: the microphone is not open (talk_down or live first)".into());
                }
                self.pump(Duration::from_millis(40)); // real time, as a mic would
            }
            self.out.line(json!({"kind": "fed", "chunks": n, "bytes": pcm.len()}));
        } else if let Some(s) = obj.get("sound").and_then(Value::as_str) {
            *lock(&self.sound.0) = match s {
                "silent" => Some(0.0),
                "playing" => Some(0.5),
                "unknown" => None,
                _ => return Err("sound is silent, playing or unknown".into()),
            };
        } else if let Some(s) = obj.get("sleep").and_then(Value::as_f64) {
            self.pump(Duration::from_secs_f64(s));
        } else if let Some(w) = obj.get("wait") {
            let timeout = Duration::from_secs_f64(w.get("timeout").and_then(Value::as_f64).unwrap_or(60.0));
            let from = self.seen.len();
            let end = Instant::now() + timeout;
            loop {
                if self.met(w, from)? {
                    break;
                }
                if Instant::now() >= end {
                    return Err(format!("timed out after {} s waiting for {w}", timeout.as_secs()));
                }
                self.pump_once(Duration::from_millis(100));
            }
        } else {
            return Err(format!("unknown step {step}"));
        }
        Ok(())
    }

    fn met(&mut self, w: &Value, from: usize) -> Result<bool, String> {
        if let Some(c) = w.get("connected").and_then(Value::as_bool) {
            return Ok((*self.ctl.conn() == Conn::Connected) == c);
        }
        if let Some(prefix) = w.get("event").and_then(Value::as_str) {
            let contains = w.get("contains").and_then(Value::as_str).unwrap_or("");
            let since = if w.get("any_time").and_then(Value::as_bool) == Some(true) {
                0
            } else {
                from
            };
            return Ok(self.seen[since..]
                .iter()
                .any(|e| e.starts_with(prefix) && e.to_lowercase().contains(&contains.to_lowercase())));
        }
        if let Some(status) = w.get("history").and_then(Value::as_str) {
            self.ctl.flush_history();
            let h = crate::history::History::load_from(&self.local_dir);
            return Ok(h.items().iter().any(|i| i.status == status));
        }
        if let Some(state) = w.get("brain").and_then(Value::as_str) {
            let v = serde_json::to_value(&self.ctl.view().brain.state).unwrap_or_default();
            return Ok(v.as_str() == Some(state));
        }
        Err(format!("unknown wait {w}"))
    }
}

/// What `heffy` was asked to run without windows.
#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    /// The fixed self-test in a throwaway folder with in-memory keys.
    SelfTest,
    /// A script, in a throwaway folder with in-memory keys too: debug builds only.
    Script,
}

/// A release build runs the built-in self-test only (U3-1): a script acts on
/// the screen with no person there. A debug build keeps the script runner for
/// development.
pub fn mode(args: &[String], debug: bool) -> Result<Mode, String> {
    if args.iter().any(|a| a == "--self-test") {
        if let Some(a) = args
            .iter()
            .find(|a| matches!(a.as_str(), "--headless-test" | "--script" | "--brain" | "--no-brain"))
        {
            return Err(format!("--self-test runs fixed steps; {a} is not taken"));
        }
        return Ok(Mode::SelfTest);
    }
    if debug {
        Ok(Mode::Script)
    } else {
        Err("this build runs no scripts; heffy --self-test checks that the app starts its brain and connects".into())
    }
}

/// `save_key_from_env` gives a script a key of this shell: debug builds only.
pub fn keys_from_env_allowed(debug: bool) -> bool {
    debug
}

/// The self-test's steps: the bundled brain on `port` with a scripted model
/// (no key, nothing sent anywhere), connect, then stay up (check-msi
/// uninstalls the app while it runs). Step 4 starting means connected.
pub fn self_test_steps(port: u16) -> Vec<Value> {
    vec![
        json!({"settings": {"brain_url": format!("ws://127.0.0.1:{port}/v1/session"), "provider": "fake:demo", "decider": "local", "stt": "", "live_provider": "", "memory_enabled": false}}),
        json!({"action": {"type": "accept_disclosure"}}),
        json!({"wait": {"connected": true, "timeout": 120}}),
        json!({"sleep": 600}),
    ]
}

/// Keys that live and die with this process: a run without windows never
/// reads or writes Credential Manager (U3-1).
#[derive(Default)]
pub struct MemKeys {
    keys: std::collections::HashMap<String, String>,
    safety: Option<String>,
}

impl KeyPort for MemKeys {
    fn set(&mut self, env: &str, value: &str) -> Result<(), String> {
        self.keys.insert(env.into(), value.trim().into());
        Ok(())
    }
    fn delete(&mut self, env: &str) -> Result<(), String> {
        self.keys.remove(env);
        Ok(())
    }
    fn status(&self) -> Vec<KeyStatus> {
        KEY_ENVS
            .iter()
            .map(|e| KeyStatus {
                env: (*e).to_string(),
                set: self.keys.contains_key(*e),
            })
            .collect()
    }
    fn brain_keys(&self, s: &Settings) -> Vec<(String, String)> {
        let mut keys: Vec<(String, String)> = crate::brainhost::key_envs_for(s)
            .iter()
            .filter_map(|e| self.keys.get(*e).map(|v| ((*e).to_string(), v.clone())))
            .collect();
        keys.extend(crate::brainhost::custom_key(s, |env| self.keys.get(env).cloned()));
        keys
    }
    fn get(&self, env: &str) -> Option<String> {
        self.keys.get(env).cloned()
    }
    fn safety_read(&self) -> crate::seal::Stored {
        match &self.safety {
            Some(json) => crate::seal::Stored::Found(json.clone()),
            None => crate::seal::Stored::Missing,
        }
    }
    fn safety_write(&mut self, s: &Settings) -> Result<(), String> {
        self.safety = Some(crate::seal::Safety::of(s).to_json());
        Ok(())
    }
}

/// Where a run keeps its keys and files, whatever it runs: in memory and in
/// a new folder of this process's own under `base` (never one that exists
/// already), with `Roaming` and `Local` inside.
pub fn sandbox(mode: &Mode, base: &std::path::Path) -> Result<(Store, PathBuf), String> {
    let tag = crate::owner::new_token()?;
    let what = match mode {
        Mode::SelfTest => "self-test",
        Mode::Script => "script",
    };
    let home = base.join(format!("heffy-{what}-{}-{}", std::process::id(), &tag[..16]));
    std::fs::create_dir(&home).map_err(|e| format!("{}: {e}", home.display()))?;
    let local_dir = home.join("Local");
    let store = Store {
        keys: Box::new(MemKeys::default()),
        data_dir: home.join("Roaming"),
        brain_log: local_dir.join("logs").join("brain.log"),
        local_dir,
    };
    Ok((store, home))
}

/// A free port on 127.0.0.1 for the self-test's brain.
fn free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    l.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}

/// A step as the trace shows it: a key value is never printed.
fn shown_step(step: &Value) -> Value {
    let mut v = step.clone();
    if let Some(a) = v.get_mut("action").and_then(Value::as_object_mut) {
        if a.contains_key("value") {
            a.insert("value".into(), json!("[redacted]"));
        }
    }
    v
}

pub fn run(args: &[String]) -> Result<(), String> {
    platform::attach_console();
    platform::dpi_aware();
    let mode = mode(args, cfg!(debug_assertions))?;
    let (mut opts, extra) = parse_options(args)?;
    opts.trace = true;
    let get = |k: &str| extra.iter().find(|(f, _)| f == k).map(|(_, v)| v.clone());
    let overall = Duration::from_secs(get("--timeout").and_then(|t| t.parse().ok()).unwrap_or(600));
    let (steps, script_name) = match mode {
        Mode::SelfTest => {
            opts.fake = true;
            (self_test_steps(free_port()?), "self-test".to_string())
        }
        Mode::Script => {
            let script_path = get("--script").ok_or("--headless-test needs --script FILE")?;
            let steps: Vec<Value> =
                serde_json::from_slice(&std::fs::read(&script_path).map_err(|e| format!("{script_path}: {e}"))?)
                    .map_err(|e| format!("{script_path}: {e}"))?;
            (steps, script_path)
        }
    };
    let (store, home) = sandbox(&mode, &std::env::temp_dir())?;
    let out_path = get("--out").map(PathBuf::from).unwrap_or_else(|| match mode {
        Mode::SelfTest => home.join("self-test.jsonl"),
        Mode::Script => std::env::temp_dir().join("heffy-headless.jsonl"),
    });
    let (data_dir, local_dir) = (store.data_dir.clone(), store.local_dir.clone());
    applog::init(&local_dir.join("logs").join("app.log"));
    log(match mode {
        Mode::SelfTest => "self-test starts",
        Mode::Script => "headless test starts",
    });

    let (atx, arx) = channel();
    let (wake_tx, wake_rx) = channel::<()>();
    let wake_tx = Mutex::new(wake_tx);
    let wake: Wake = Arc::new(move || {
        let _ = lock(&wake_tx).send(());
    });
    let (itx, irx) = channel();
    let mic = ScriptMic::default();
    let sound = ScriptSound::default();
    let voice: session::SharedVoice = Arc::new(Mutex::new(None));
    let mut ports = ports_in(
        store,
        &opts,
        itx.clone(),
        wake.clone(),
        Box::new(mic.clone()),
        Box::new(Silent),
        voice,
        Box::new(sound.clone()),
        Box::new(super::ports::NeverAway),
    )?;
    // A headless run has no person to answer the Save-as dialog: the
    // export port reports completion with an error instead (026-L6).
    ports.diag = super::ports::no_diag(itx.clone(), wake.clone());
    let ctl = Controller::new(opts.clone(), ports, arx, wake, (itx, irx));
    let mut r = Runner {
        ctl,
        wake_rx,
        out: Out {
            file: File::create(&out_path).ok(),
            start: Instant::now(),
        },
        seen: Vec::new(),
        mic,
        sound,
        actions: atx,
        local_dir: local_dir.clone(),
    };
    r.out.line(json!({"kind": "start", "script": script_name, "fake": opts.fake, "no_brain": opts.no_brain, "brain": opts.brain_url, "home": home, "data_dir": data_dir, "local_dir": local_dir}));
    r.ctl.start();
    r.pump_once(Duration::ZERO);
    let started = Instant::now();
    let mut result = Ok(());
    for (i, step) in steps.iter().enumerate() {
        r.out
            .line(json!({"kind": "step", "n": i + 1, "step": shown_step(step)}));
        if started.elapsed() > overall {
            result = Err(format!("the script ran over {} s", overall.as_secs()));
            break;
        }
        if let Err(e) = r.step(step) {
            result = Err(format!("step {}: {e}", i + 1));
            break;
        }
    }
    r.ctl.shutdown();
    r.pump(Duration::from_millis(300));
    std::thread::sleep(Duration::from_secs(1)); // the worker stops the brain
    match &result {
        Ok(()) => r.out.line(json!({"kind": "done", "ok": true})),
        Err(e) => r.out.line(json!({"kind": "done", "ok": false, "error": e})),
    }
    log(&format!(
        "headless test ends: {}",
        if result.is_ok() { "ok" } else { "failed" }
    ));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// U3-1: a release build runs no script at all, only the fixed
    /// self-test; a debug build keeps the script runner.
    #[test]
    fn a_release_build_runs_the_self_test_only() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(mode(&a(&["--self-test"]), false), Ok(Mode::SelfTest));
        assert_eq!(
            mode(&a(&["--self-test", "--out", "x.jsonl", "--timeout", "900"]), false),
            Ok(Mode::SelfTest)
        );
        for bad in [
            &["--headless-test", "--fake", "--script", "s.json"][..],
            &["--headless-test", "--script", "s.json"],
            &["--headless-test"],
        ] {
            let e = mode(&a(bad), false).unwrap_err();
            assert!(e.contains("--self-test"), "{e}");
        }
        for bad in [
            &["--self-test", "--script", "s.json"][..],
            &["--self-test", "--brain", "ws://127.0.0.1:1/v1/session"],
            &["--self-test", "--no-brain"],
        ] {
            assert!(mode(&a(bad), false).is_err(), "{bad:?}");
            assert!(mode(&a(bad), true).is_err(), "{bad:?}");
        }
        assert_eq!(
            mode(&a(&["--headless-test", "--script", "s.json"]), true),
            Ok(Mode::Script)
        );
        assert!(keys_from_env_allowed(true));
        assert!(!keys_from_env_allowed(false));
    }

    /// The self-test's steps are the ones check-msi.ps1 needs and nothing
    /// that touches keys; they parse as the runner's steps.
    #[test]
    fn the_self_test_steps_are_fixed_and_hold_no_key() {
        let steps = self_test_steps(8795);
        assert_eq!(steps.len(), 4, "check-msi waits for step 4 to start");
        assert_eq!(steps[0]["settings"]["brain_url"], "ws://127.0.0.1:8795/v1/session");
        assert_eq!(steps[0]["settings"]["provider"], "fake:demo");
        assert_eq!(steps[1]["action"]["type"], "accept_disclosure");
        assert_eq!(steps[2]["wait"]["connected"], true);
        assert!(
            steps[3]["sleep"].as_f64().unwrap() >= 300.0,
            "stays up for the uninstall"
        );
        let text = serde_json::to_string(&steps).unwrap();
        for word in ["save_key", "delete_key", "value", "env"] {
            assert!(!text.contains(word), "{word} in {text}");
        }
        let base: Value = serde_json::to_value(Settings::default()).unwrap();
        let mut merged = base.as_object().unwrap().clone();
        for (k, v) in steps[0]["settings"].as_object().unwrap() {
            assert!(merged.contains_key(k), "{k} is a settings field");
            merged.insert(k.clone(), v.clone());
        }
        serde_json::from_value::<Settings>(Value::Object(merged)).unwrap();
        serde_json::from_value::<UiAction>(steps[1]["action"].clone()).unwrap();
    }

    /// U3-1: the folders of the self-test and of a script are new ones of
    /// their own, never the profile's, and their keys and protected settings
    /// never reach Credential Manager. A script used to run on the profile and
    /// left the person's app on the scripted model.
    #[test]
    fn a_run_without_windows_keeps_everything_in_a_new_folder_and_in_memory() {
        let base = crate::settings::temp_dir("selftest");
        for mode in [Mode::SelfTest, Mode::Script] {
            let (mut s, home) = sandbox(&mode, &base).unwrap();
            assert_eq!(home.parent().unwrap(), base);
            assert!(s.data_dir.starts_with(&home) && s.local_dir.starts_with(&home));
            assert!(s.brain_log.starts_with(&s.local_dir));
            assert_ne!(s.data_dir, crate::settings::data_dir());
            assert_ne!(s.local_dir, crate::settings::local_dir());
            assert_eq!(s.keys.safety_read(), crate::seal::Stored::Missing, "{mode:?}");
            s.keys.safety_write(&Settings::default()).unwrap();
            let (other, _) = sandbox(&mode, &base).unwrap();
            assert_ne!(other.data_dir, s.data_dir, "every run gets a new folder");
            assert_eq!(other.keys.safety_read(), crate::seal::Stored::Missing, "{mode:?}");
        }
        let mut keys = MemKeys::default();
        keys.set("OPENROUTER_API_KEY", " sk-mem \n").unwrap();
        assert!(keys.status().iter().any(|k| k.env == "OPENROUTER_API_KEY" && k.set));
        assert_eq!(
            keys.safety_read(),
            crate::seal::Stored::Missing,
            "a copy of its own, in memory"
        );
        keys.safety_write(&Settings::default()).unwrap();
        assert!(matches!(keys.safety_read(), crate::seal::Stored::Found(_)));
        assert_eq!(MemKeys::default().safety_read(), crate::seal::Stored::Missing);
        #[cfg(windows)]
        assert_eq!(
            crate::keys::KeyStore::with_service("dev.heffy.app.never-used").get("OPENROUTER_API_KEY"),
            None
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_traced_step_never_shows_a_key_value() {
        let step = json!({"action": {"type": "save_key", "env": "OPENROUTER_API_KEY", "value": "sk-or-secret"}});
        let shown = shown_step(&step).to_string();
        assert!(
            !shown.contains("sk-or-secret") && shown.contains("[redacted]"),
            "{shown}"
        );
        assert_eq!(shown_step(&json!({"sleep": 1})), json!({"sleep": 1}));
    }
}
