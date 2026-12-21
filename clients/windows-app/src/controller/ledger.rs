//! The exactly-once ledger of task actions (issue #11).
//!
//! The same planner step must never click, type or launch twice. The brain
//! sends every action line with a durable, globally unique `task_id` and a
//! `step_id` bound to that one command; this module keeps, per task, one
//! record per step and answers a repeated step instead of running it again:
//!
//! - `Applied`/`Done`: nothing runs; the client reports `already_applied`.
//! - `Uncertain` (the app was interrupted with the step running, or the
//!   outcome was partial or ambiguous): nothing runs again blindly; the
//!   client reports `uncertain` and the planner reads a fresh screen first.
//! - `Failed` (a confirmed no-effect failure): it runs again only when the
//!   brain re-sends the step with an explicit `retry`; without it the client
//!   reports `not_retried`.
//!
//! Moves, releases and safety cleanup never carry a step id and are never
//! deduplicated. Only a command with both ids reaches the ledger.
//!
//! The idempotency key is SHA-256 over the action (kind, its own parameters,
//! and the SHA-256 of any typed text), the app or display identity, the
//! target element's id and name, the task id and the step id. The record is
//! looked up by the immutable task id and step id first, so an element
//! table that expired between the reservation and the finish (or a re-send)
//! cannot change the key or lose the original target fingerprint. The file
//! stores only hashes, states, times and the brain's ids: no screen content,
//! no typed text.
//!
//! `Started` is written to disk before the side effect is posted; if that
//! write fails the input is blocked and the error says so. Records are never
//! pruned while a task can be replayed: a task's records are removed only
//! when the brain reports the task finished (safely retired), so neither
//! size limit can drop a step that might still be replayed.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use heffy_client_core::protocol::WireCommand;
use heffy_client_core::session::{LedgerCall, LedgerHook, LedgerOutcome, LedgerStep};

use crate::settings::{read_json, write_json};

/// `ledger.json` beside the history file in the app's local data folder.
pub const FILE: &str = "ledger.json";
/// Size the old pruning kept to; records are retained past this while their
/// task can still be replayed (see [`Ledger::retire`]).
pub const MAX_STEPS: usize = 512;
/// Tasks the old pruning kept; active tasks are retained past this too.
pub const MAX_TASKS: usize = 64;

/// What a step is, in the order it moves through. `Done` is reserved for a
/// planner confirmation (an `observed` the brain vouched for); every step
/// the client ran well ends `Applied`, which answers the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepState {
    Planned,
    Started,
    Applied,
    Done,
    Failed,
    Uncertain,
}

/// The ledger's answer to a step it already knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The step is applied: never run it again.
    AlreadyApplied,
    /// The step may have run; the planner must look before anything repeats.
    Uncertain,
    /// The step failed with no effect earlier and this line carries no `retry`.
    NotRetried,
}

impl Answer {
    fn status(self) -> &'static str {
        match self {
            Answer::AlreadyApplied => "already_applied",
            Answer::Uncertain => "uncertain",
            Answer::NotRetried => "not_retried",
        }
    }
}

/// One recorded step: only hashes, its state and when it last changed.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Step {
    pub state: StepState,
    /// Unix seconds the state was last written.
    pub updated: u64,
    /// SHA-256 of the action (kind, parameters, typed text): detects a step
    /// id reused for a different action without storing either in clear.
    #[serde(default)]
    pub action: String,
    /// The full idempotency key kept from the original reservation.
    #[serde(default)]
    pub key: String,
}

/// The ledger, in memory and (unless built for tests) in its JSON file.
#[derive(Debug, Default)]
pub struct Ledger {
    /// `None`: memory only, nothing saved (the unit tests).
    path: Option<PathBuf>,
    /// task id -> step id -> step.
    tasks: std::collections::BTreeMap<String, std::collections::BTreeMap<String, Step>>,
}

impl Ledger {
    /// The ledger of this installation: the saved file, if there is one.
    /// A step that was running when the app last quit never ran to its end
    /// as far as anyone can tell: it becomes `Uncertain`.
    pub fn load_at(path: PathBuf) -> Ledger {
        let mut l = Ledger::in_memory();
        l.path = Some(path);
        if let Some(tasks) = read_json::<Saved>(l.path.as_ref().unwrap()) {
            for (task, steps) in tasks.tasks {
                let map: std::collections::BTreeMap<String, Step> = steps
                    .into_iter()
                    .map(|(step_id, mut s)| {
                        if s.state == StepState::Started {
                            s.state = StepState::Uncertain;
                        }
                        (step_id, s)
                    })
                    .collect();
                if !map.is_empty() {
                    l.tasks.insert(task, map);
                }
            }
        }
        l
    }

    /// A ledger that keeps nothing on disk (the unit tests).
    pub fn in_memory() -> Ledger {
        Ledger::default()
    }

    /// A test ledger backed by `path`.
    #[cfg(test)]
    pub fn test_at(path: PathBuf) -> Ledger {
        Ledger {
            path: Some(path),
            tasks: Default::default(),
        }
    }

    /// What the ledger says about a step about to run. `Ok(None)` records it
    /// `Started` on disk and lets it run; `Ok(Some(_))` answers it without
    /// acting; `Err(_)` blocks it because the durable record could not be
    /// written (or the step id was reused for another action).
    pub fn before(
        &mut self,
        task: &str,
        step_id: &str,
        action: &str,
        key: &str,
        retry: bool,
    ) -> Result<Option<Answer>, String> {
        if task.is_empty() || step_id.is_empty() {
            return Err("ledger_bad_ids: the task id and step id are both required".into());
        }
        let existing = self.tasks.get(task).and_then(|steps| steps.get(step_id)).cloned();
        if let Some(rec) = existing {
            if rec.action != action {
                return Err("ledger_conflict: the step id was already used for another action".into());
            }
            match rec.state {
                StepState::Applied | StepState::Done => return Ok(Some(Answer::AlreadyApplied)),
                StepState::Uncertain | StepState::Started => return Ok(Some(Answer::Uncertain)),
                StepState::Failed if !retry => return Ok(Some(Answer::NotRetried)),
                StepState::Failed | StepState::Planned => {
                    let started = Step {
                        state: StepState::Started,
                        updated: now(),
                        action: rec.action.clone(),
                        key: rec.key.clone(),
                    };
                    self.tasks.get_mut(task).unwrap().insert(step_id.into(), started);
                    if let Err(e) = self.save() {
                        self.tasks.get_mut(task).unwrap().insert(step_id.into(), rec);
                        return Err(format!("ledger_storage_failed: {e}"));
                    }
                    return Ok(None);
                }
            }
        }
        let started = Step {
            state: StepState::Started,
            updated: now(),
            action: action.into(),
            key: key.into(),
        };
        let created_task = !self.tasks.contains_key(task);
        self.tasks
            .entry(task.into())
            .or_default()
            .insert(step_id.into(), started);
        if let Err(e) = self.save() {
            if let Some(steps) = self.tasks.get_mut(task) {
                steps.remove(step_id);
            }
            if created_task && self.tasks.get(task).is_some_and(|s| s.is_empty()) {
                self.tasks.remove(task);
            }
            return Err(format!("ledger_storage_failed: {e}"));
        }
        Ok(None)
    }

    /// The step's side effect finished as `outcome`. Only a step this ledger
    /// let run (still `Started`) is finalized; an answered step is untouched.
    pub fn after(&mut self, task: &str, step_id: &str, outcome: LedgerOutcome) {
        let Some(steps) = self.tasks.get_mut(task) else { return };
        let Some(step) = steps.get_mut(step_id) else { return };
        if step.state != StepState::Started {
            return;
        }
        step.state = match outcome {
            LedgerOutcome::Applied => StepState::Applied,
            LedgerOutcome::Failed => StepState::Failed,
            LedgerOutcome::Uncertain => StepState::Uncertain,
        };
        step.updated = now();
        // If this write fails the disk still says Started, which loads as
        // Uncertain: safer than pretending the step ran cleanly.
        let _ = self.save();
    }

    /// The task is safely finished: its records can no longer be replayed and
    /// are removed. If the file cannot be written the records are kept.
    pub fn retire(&mut self, task: &str) -> Result<(), String> {
        let Some(removed) = self.tasks.remove(task) else {
            return Ok(());
        };
        if let Err(e) = self.save() {
            self.tasks.insert(task.into(), removed);
            return Err(format!("ledger_storage_failed: {e}"));
        }
        Ok(())
    }

    /// Writes the file (never in memory-only ledgers).
    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        let saved = Saved {
            tasks: self
                .tasks
                .iter()
                .map(|(t, s)| (t.clone(), s.iter().map(|(k, v)| (k.clone(), v.clone())).collect()))
                .collect(),
        };
        write_json(path, &saved)
    }

    /// The states a task's steps are in (the controller may show it).
    pub fn task_steps(&self, task: &str) -> Vec<(String, StepState)> {
        self.tasks
            .get(task)
            .map(|s| s.iter().map(|(k, v)| (k.clone(), v.state)).collect())
            .unwrap_or_default()
    }

    /// Every task id currently retained (tests and diagnostics).
    pub fn tasks(&self) -> Vec<String> {
        self.tasks.keys().cloned().collect()
    }
}

/// What `ledger.json` holds.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Saved {
    tasks: std::collections::BTreeMap<String, std::collections::BTreeMap<String, Step>>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ------------------------------------------------------------------ the key

/// SHA-256 of the action itself: its kind, parameters and the SHA-256 of any
/// typed text. It excludes the target element's own name and the app (which
/// can expire or change between a reservation and a re-send).
pub fn action_of(step: &LedgerStep<'_>) -> String {
    let text = step.text.map(|t| sha256_hex(t.as_bytes())).unwrap_or_default();
    sha256_hex(format!("\u{1}{}\u{1}{}\u{1}{text}", step.kind, step.detail).as_bytes())
}

/// The idempotency key of one step: SHA-256 over the action, the app or
/// display identity, the target element, the task id and the step id.
pub fn key_of(step: &LedgerStep<'_>) -> String {
    let action = action_of(step);
    let app = match step.app {
        Some(b) => format!("pid:{}:{}", b.pid, b.start_time),
        None => format!("display:{}", step.display),
    };
    let element = match &step.element {
        Some((table, n, name)) => format!("{table}:{n}:{}", name.as_deref().unwrap_or("")),
        None => String::new(),
    };
    let task = step.cmd.task_id.as_deref().unwrap_or("");
    let step_id = step.cmd.step_id.as_deref().unwrap_or("");
    sha256_hex(format!("{action}\u{1}{app}\u{1}{element}\u{1}{task}\u{1}{step_id}").as_bytes())
}

// ----------------------------------------------------------- the app's hook

/// The ledger's hook for the session: answers before a side effect, records
/// what came of it, and retires a finished task.
pub fn hook(ledger: Arc<Mutex<Ledger>>) -> LedgerHook {
    Box::new(move |call| match call {
        LedgerCall::Before(step) => {
            let (task, step_id, retry) = ids(step.cmd);
            if task.is_empty() || step_id.is_empty() {
                return None;
            }
            let action = action_of(step);
            let key = key_of(step);
            let mut l = match ledger.lock() {
                Ok(l) => l,
                Err(_) => return Some(Err("ledger_storage_failed: the ledger is unavailable".into())),
            };
            match l.before(&task, &step_id, &action, &key, retry) {
                Ok(None) => None,
                Ok(Some(a)) => Some(Ok(observation(a, &task, &step_id))),
                Err(e) => Some(Err(e)),
            }
        }
        LedgerCall::After { cmd, outcome } => {
            let (task, step_id, _) = ids(cmd);
            if task.is_empty() || step_id.is_empty() {
                return None;
            }
            if let Ok(mut l) = ledger.lock() {
                l.after(&task, &step_id, *outcome);
            }
            None
        }
        LedgerCall::Retire(task) => {
            if !task.is_empty()
                && let Ok(mut l) = ledger.lock()
            {
                let _ = l.retire(task);
            }
            None
        }
    })
}

/// `(task_id, step_id, retry)` of a command; empty strings when the brain
/// sent none (the session only calls the ledger with both ids).
fn ids(c: &WireCommand) -> (String, String, bool) {
    (
        c.task_id.clone().unwrap_or_default(),
        c.step_id.clone().unwrap_or_default(),
        c.retry == Some(true),
    )
}

/// The `observed` object of a ledgered result (protocol `StepObservation`).
fn observation(a: Answer, task: &str, step_id: &str) -> serde_json::Value {
    serde_json::json!({ "via": "ledger", "status": a.status(), "task_id": task, "step_id": step_id })
}

// ------------------------------------------------------------------ SHA-256

/// SHA-256, as FIPS 180-4. The tree's other SHA-256 (`update::hash_reader`)
/// uses Windows' CNG, which is Windows only; the ledger runs the same way
/// on every target the client crate builds for.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Hasher::new();
    h.update(data);
    let d = h.finish();
    d.iter().map(|b| format!("{b:02x}")).collect()
}

struct Hasher {
    state: [u32; 8],
    buf: [u8; 64],
    used: usize,
    len: u64,
}

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
    0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
    0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
    0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
    0xc67178f2,
];

impl Hasher {
    fn new() -> Hasher {
        Hasher {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0; 64],
            used: 0,
            len: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.len = self.len.wrapping_add(data.len() as u64);
        if self.used > 0 {
            let take = (64 - self.used).min(data.len());
            self.buf[self.used..self.used + take].copy_from_slice(&data[..take]);
            self.used += take;
            data = &data[take..];
            if self.used == 64 {
                let block = self.buf;
                self.compress(&block);
                self.used = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.used = data.len();
        }
    }

    fn finish(mut self) -> [u8; 32] {
        let bits = self.len.wrapping_mul(8);
        self.update(&[0x80]);
        while self.used != 56 {
            self.update(&[0]);
        }
        // update() counts what it absorbs: undo the padding's count first.
        self.len = 0;
        self.update(&bits.to_be_bytes());
        let mut out = [0u8; 32];
        for (i, w) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        let add = [a, b, c, d, e, f, g, h];
        for (s, v) in self.state.iter_mut().zip(add) {
            *s = s.wrapping_add(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use heffy_client_core::lines::{Button, Line};
    use heffy_client_core::privacy::TargetBinding;
    use serde_json::json;

    fn command(task: &str, step: &str, retry: bool) -> WireCommand {
        serde_json::from_value(json!({
            "cmd_id": "c_1", "line": "click 10 20", "task_id": task, "step_id": step, "retry": retry,
        }))
        .unwrap()
    }

    fn step<'a>(c: &'a WireCommand, line: &'a Line) -> LedgerStep<'a> {
        let (kind, detail, text) = match line {
            Line::Click { x, y, button, count } => (
                "click",
                format!(
                    "{x} {y} {} {count}",
                    match button {
                        Button::Left => "left",
                        Button::Right => "right",
                        Button::Middle => "middle",
                    }
                ),
                None,
            ),
            Line::Type { text } => ("type", String::new(), Some(text.as_str())),
            Line::TypeElement { n, text } => ("type_element", n.to_string(), Some(text.as_str())),
            Line::Move { x, y } => ("move", format!("{x} {y}"), None),
            _ => ("other", String::new(), None),
        };
        LedgerStep {
            cmd: c,
            kind,
            detail,
            text,
            app: None,
            display: 1,
            element: None,
        }
    }

    fn click() -> Line {
        Line::Click {
            x: 10,
            y: 20,
            button: Button::Left,
            count: 1,
        }
    }

    /// Reserves a step and finishes it with `outcome`.
    fn run_step(l: &mut Ledger, task: &str, step_id: &str, line: &Line, outcome: LedgerOutcome) {
        let c = command(task, step_id, false);
        let s = step(&c, line);
        let a = action_of(&s);
        let k = key_of(&s);
        assert_eq!(
            l.before(task, step_id, &a, &k, false).unwrap(),
            None,
            "{task}/{step_id}"
        );
        l.after(task, step_id, outcome);
    }

    #[test]
    fn sha256_matches_the_official_test_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        let mut h = Hasher::new();
        h.update(b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmno");
        h.update(b"ijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu");
        let d = h.finish();
        let got: String = d.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(got, "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1");
    }

    #[test]
    fn a_repeated_step_answers_already_applied_and_runs_once() {
        let c = command("7", "s1", false);
        let line = click();
        let s = step(&c, &line);
        let action = action_of(&s);
        let key = key_of(&s);
        let mut l = Ledger::in_memory();
        assert_eq!(l.before("7", "s1", &action, &key, false), Ok(None));
        l.after("7", "s1", LedgerOutcome::Applied);
        assert_eq!(l.task_steps("7"), vec![("s1".into(), StepState::Applied)]);
        assert_eq!(
            l.before("7", "s1", &action, &key, false),
            Ok(Some(Answer::AlreadyApplied))
        );
        assert_eq!(
            l.before("7", "s1", &action, &key, true),
            Ok(Some(Answer::AlreadyApplied))
        );
    }

    #[test]
    fn a_b_a_are_three_distinct_steps_and_each_runs() {
        let mut l = Ledger::in_memory();
        for step_id in ["s1", "s2", "s3"] {
            let c = command("7", step_id, false);
            let line = click();
            let s = step(&c, &line);
            assert_eq!(
                l.before("7", step_id, &action_of(&s), &key_of(&s), false),
                Ok(None),
                "{step_id}"
            );
            l.after("7", step_id, LedgerOutcome::Applied);
        }
        assert_eq!(l.task_steps("7").len(), 3);
    }

    #[test]
    fn a_step_left_running_becomes_uncertain_after_a_restart_and_never_repeats() {
        let c = command("7", "s1", false);
        let line = Line::Type { text: "secret".into() };
        let s = step(&c, &line);
        let action = action_of(&s);
        let key = key_of(&s);
        let dir = crate::settings::temp_dir("ledger");
        let path = dir.join("ledger.json");
        let mut l = Ledger::test_at(path.clone());
        assert_eq!(l.before("7", "s1", &action, &key, false), Ok(None));
        let started: Saved = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            started.tasks["7"]["s1"].state,
            StepState::Started,
            "on disk before the run"
        );
        drop(l);
        let mut reloaded = Ledger::load_at(path);
        assert_eq!(reloaded.task_steps("7"), vec![("s1".into(), StepState::Uncertain)]);
        assert_eq!(
            reloaded.before("7", "s1", &action, &key, false),
            Ok(Some(Answer::Uncertain))
        );
        assert_eq!(
            reloaded.before("7", "s1", &action, &key, true),
            Ok(Some(Answer::Uncertain))
        );
    }

    #[test]
    fn a_failed_step_reruns_only_with_the_retry_flag() {
        let c = command("7", "s1", false);
        let line = click();
        let s = step(&c, &line);
        let action = action_of(&s);
        let key = key_of(&s);
        let mut l = Ledger::in_memory();
        assert_eq!(l.before("7", "s1", &action, &key, false), Ok(None));
        l.after("7", "s1", LedgerOutcome::Failed);
        assert_eq!(l.before("7", "s1", &action, &key, false), Ok(Some(Answer::NotRetried)));
        assert_eq!(l.before("7", "s1", &action, &key, true), Ok(None));
        l.after("7", "s1", LedgerOutcome::Applied);
        assert_eq!(l.task_steps("7"), vec![("s1".into(), StepState::Applied)]);
    }

    #[test]
    fn a_partial_or_ambiguous_outcome_is_uncertain_and_never_retried() {
        let c = command("7", "s1", false);
        let line = Line::Type { text: "secret".into() };
        let s = step(&c, &line);
        let action = action_of(&s);
        let key = key_of(&s);
        let mut l = Ledger::in_memory();
        assert_eq!(l.before("7", "s1", &action, &key, false), Ok(None));
        l.after("7", "s1", LedgerOutcome::Uncertain);
        assert_eq!(l.task_steps("7"), vec![("s1".into(), StepState::Uncertain)]);
        assert_eq!(l.before("7", "s1", &action, &key, false), Ok(Some(Answer::Uncertain)));
        assert_eq!(l.before("7", "s1", &action, &key, true), Ok(Some(Answer::Uncertain)));
    }

    #[test]
    fn an_after_for_a_step_the_ledger_answered_changes_nothing() {
        let c = command("7", "s1", false);
        let line = click();
        let s = step(&c, &line);
        let action = action_of(&s);
        let key = key_of(&s);
        let mut l = Ledger::in_memory();
        l.after("7", "s1", LedgerOutcome::Applied); // no recorded step: nothing appears
        assert!(l.task_steps("7").is_empty());
        assert_eq!(l.before("7", "s1", &action, &key, false), Ok(None));
        l.after("7", "s1", LedgerOutcome::Applied);
        l.after("7", "s1", LedgerOutcome::Failed); // too late: it already ended applied
        assert_eq!(l.task_steps("7"), vec![("s1".into(), StepState::Applied)]);
    }

    #[test]
    fn a_storage_failure_blocks_the_step_and_leaves_no_started_record() {
        let dir = crate::settings::temp_dir("ledger");
        let path = dir.join("ledger.json");
        std::fs::create_dir(&path).unwrap(); // write_json cannot rename over a directory
        let mut l = Ledger::test_at(path);
        let c = command("7", "s1", false);
        let line = click();
        let s = step(&c, &line);
        let err = l.before("7", "s1", &action_of(&s), &key_of(&s), false).unwrap_err();
        assert!(err.starts_with("ledger_storage_failed:"), "{err}");
        assert!(l.task_steps("7").is_empty(), "no in-memory Started step was kept");
    }

    #[test]
    fn the_file_holds_no_clear_text() {
        let dir = crate::settings::temp_dir("ledger");
        let path = dir.join("ledger.json");
        let mut l = Ledger::test_at(path.clone());
        for (step_id, text) in [("s1", "Hunter2 and a whole sentence"), ("s2", "\u{4e2d}\u{6587} text")] {
            let c = command("7", step_id, false);
            let line = Line::Type { text: text.into() };
            let s = step(&c, &line);
            assert_eq!(l.before("7", step_id, &action_of(&s), &key_of(&s), false), Ok(None));
            l.after("7", step_id, LedgerOutcome::Applied);
        }
        let bytes = std::fs::read(&path).unwrap();
        let body = String::from_utf8_lossy(&bytes).to_lowercase();
        for secret in ["hunter2", "sentence", "\u{4e2d}\u{6587}", "click", "notepad", "button"] {
            assert!(!body.contains(secret), "the ledger file says {secret}");
        }
        let parsed: Saved = serde_json::from_slice(&bytes).unwrap();
        assert!(parsed.tasks.contains_key("7"));
        assert_eq!(parsed.tasks["7"]["s1"].state, StepState::Applied);
    }

    #[test]
    fn different_targets_texts_and_actions_make_different_keys_and_actions() {
        let c1 = command("7", "s1", false);
        let c2 = command("7", "s1", false);
        let c3 = command("8", "s1", false);
        let c4 = command("7", "s2", false);
        let click = click();
        let k1 = key_of(&step(&c1, &click));
        let k2 = key_of(&step(&c1, &Line::Type { text: "hello".into() }));
        assert_ne!(k1, k2);
        assert_ne!(k1, key_of(&step(&c3, &click)), "another task");
        assert_ne!(k1, key_of(&step(&c4, &click)), "another step");
        assert_ne!(k1, key_of(&step(&c1, &Line::Double { x: 10, y: 20 })));
        assert_eq!(k2, key_of(&step(&c2, &Line::Type { text: "hello".into() })));
        assert_ne!(k2, key_of(&step(&c1, &Line::Type { text: "HELLO".into() })));
        // Element lines include the target and the typed text (el_type).
        let line_a = Line::TypeElement { n: 3, text: "a".into() };
        let line_b = Line::TypeElement { n: 3, text: "b".into() };
        let el1 = step(&c1, &line_a);
        let el2 = step(&c1, &line_b);
        assert_ne!(key_of(&el1), key_of(&el2));
        assert_ne!(action_of(&el1), action_of(&el2));
        // The bound app instance is part of the key.
        let mut bound = step(&c1, &click);
        bound.app = Some(TargetBinding { pid: 42, start_time: 7 });
        assert_ne!(k1, key_of(&bound));
        // The element fingerprint (table, number, name) is part of the key.
        let mut el = step(&c1, &click);
        el.element = Some(("t1".into(), 3, Some("Save".into())));
        let el_key = key_of(&el);
        assert_ne!(k1, el_key);
        let mut renamed = step(&c1, &click);
        renamed.element = Some(("t1".into(), 3, Some("Send".into())));
        assert_ne!(el_key, key_of(&renamed));
        // Moves are never ledger steps at all (the session filters them out);
        // their key still differs by coordinates if one ever got here.
        assert_ne!(
            key_of(&step(&c1, &Line::Move { x: 1, y: 2 })),
            key_of(&step(&c1, &Line::Move { x: 1, y: 3 }))
        );
    }

    #[test]
    fn an_expired_target_keeps_the_original_fingerprint_and_finishes_the_reservation() {
        let c = command("7", "s1", false);
        let line = Line::PressElement { n: 3 };
        let mut s = step(&c, &line);
        s.element = Some(("t1".into(), 3, Some("Save".into())));
        let action = action_of(&s);
        let key = key_of(&s);
        let mut l = Ledger::in_memory();
        assert_eq!(l.before("7", "s1", &action, &key, false), Ok(None));
        // The table expired: a re-send now has no element fingerprint. The
        // lookup by task id and step id still answers from the stored record.
        let mut expired = step(&c, &line);
        expired.element = None;
        assert_eq!(action_of(&expired), action);
        assert_ne!(key_of(&expired), key, "the recomputed key would differ");
        assert_eq!(
            l.before("7", "s1", &action, &key_of(&expired), false),
            Ok(Some(Answer::Uncertain))
        );
        // Finishing by the immutable ids finalizes the execution that reserved it.
        l.after("7", "s1", LedgerOutcome::Applied);
        assert_eq!(l.task_steps("7"), vec![("s1".into(), StepState::Applied)]);
        assert_eq!(
            l.before("7", "s1", &action, &key_of(&expired), false),
            Ok(Some(Answer::AlreadyApplied))
        );
    }

    #[test]
    fn a_step_id_reused_for_another_action_is_refused_not_skipped() {
        let c = command("7", "s1", false);
        let click = click();
        let new_text = Line::Type { text: "new".into() };
        let old = step(&c, &click);
        let other = step(&c, &new_text);
        let mut l = Ledger::in_memory();
        assert_eq!(l.before("7", "s1", &action_of(&old), &key_of(&old), false), Ok(None));
        l.after("7", "s1", LedgerOutcome::Applied);
        let err = l
            .before("7", "s1", &action_of(&other), &key_of(&other), false)
            .unwrap_err();
        assert!(err.starts_with("ledger_conflict:"), "{err}");
        assert_eq!(l.task_steps("7"), vec![("s1".into(), StepState::Applied)]);
    }

    #[test]
    fn records_are_retained_past_both_size_limits_until_the_task_is_retired() {
        let mut l = Ledger::in_memory();
        let line = click();
        // One task with more steps than MAX_STEPS: applied, uncertain and a
        // newly started step all stay replayable.
        let total = MAX_STEPS + 12;
        for n in 0..total {
            let step_id = format!("s{n}");
            let outcome = match n % 3 {
                0 => LedgerOutcome::Applied,
                1 => LedgerOutcome::Uncertain,
                _ => LedgerOutcome::Failed,
            };
            run_step(&mut l, "big", &step_id, &line, outcome);
        }
        // A step currently Started (reserved, not finished) also stays.
        let c = command("big", "live", false);
        let s = step(&c, &line);
        assert_eq!(l.before("big", "live", &action_of(&s), &key_of(&s), false), Ok(None));
        assert_eq!(l.task_steps("big").len(), total + 1, "nothing dropped past MAX_STEPS");
        for (n, last) in [(0usize, false), (1, false), (2, false), (total - 1, true)] {
            let owned;
            let step_id: &str = if last {
                owned = format!("s{}", total - 1);
                &owned
            } else {
                match n {
                    0 => "s0",
                    1 => "s1",
                    _ => "s2",
                }
            };
            let c = command("big", step_id, false);
            let s = step(&c, &line);
            let expect = match n % 3 {
                0 => Answer::AlreadyApplied,
                1 => Answer::Uncertain,
                _ => Answer::NotRetried,
            };
            assert_eq!(
                l.before("big", step_id, &action_of(&s), &key_of(&s), false),
                Ok(Some(expect)),
                "{step_id}"
            );
        }
        // More tasks than MAX_TASKS, all with records that may be replayed.
        for t in 0..(MAX_TASKS + 12) {
            let task = format!("task{t}");
            run_step(&mut l, &task, "s1", &line, LedgerOutcome::Applied);
        }
        assert!(l.tasks().len() > MAX_TASKS, "nothing dropped past MAX_TASKS");
        let old = command("task0", "s1", false);
        let os = step(&old, &line);
        assert_eq!(
            l.before("task0", "s1", &action_of(&os), &key_of(&os), false),
            Ok(Some(Answer::AlreadyApplied))
        );
        let big_step = command("big", "s0", false);
        let bs = step(&big_step, &line);
        assert_eq!(
            l.before("big", "s0", &action_of(&bs), &key_of(&bs), false),
            Ok(Some(Answer::AlreadyApplied))
        );
        // Retiring a task drops only its own records.
        l.retire("task0").unwrap();
        assert!(l.task_steps("task0").is_empty());
        assert!(l.task_steps("big").len() == total + 1);
        let after_retire = command("task0", "s1", false);
        let ar = step(&after_retire, &line);
        // Once safely retired, the executor keeps task ids globally unique,
        // so a new task never shares this id; a stale replay is a new step.
        assert_eq!(l.before("task0", "s1", &action_of(&ar), &key_of(&ar), false), Ok(None));
    }

    #[test]
    fn records_survive_a_reload_past_the_limits() {
        let dir = crate::settings::temp_dir("ledger");
        let path = dir.join("ledger.json");
        let mut l = Ledger::test_at(path.clone());
        let line = click();
        for t in 0..(MAX_TASKS + 2) {
            let task = format!("t{t}");
            run_step(&mut l, &task, "s1", &line, LedgerOutcome::Applied);
            run_step(&mut l, &task, "s2", &line, LedgerOutcome::Uncertain);
        }
        drop(l);
        let mut l = Ledger::load_at(path);
        for t in [0usize, 1, MAX_TASKS + 1] {
            let task = format!("t{t}");
            for (step_id, expect) in [("s1", Answer::AlreadyApplied), ("s2", Answer::Uncertain)] {
                let c = command(&task, step_id, false);
                let s = step(&c, &line);
                assert_eq!(
                    l.before(&task, step_id, &action_of(&s), &key_of(&s), false),
                    Ok(Some(expect)),
                    "{task}/{step_id}"
                );
            }
        }
    }
}
