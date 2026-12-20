//! "Keep it on this PC": the vision model and the speech model Heffy runs
//! itself, in one choice (setup's model step and Settings > Models).
//!
//! The brain's `offline plan|install|remove` command does the work
//! (`heffy.cli.cmd_offline`); it runs on the speech-model worker, one
//! process at a time, so a speech download and this one never overlap.
//! Install downloads both models (resumable), then asks the vision model
//! where the Save button is on a sample picture: only when that passes does
//! Heffy switch to it. Then the planner is `local:<model>`, speech is the
//! model on this PC, the safety check is the offline one, the brain gets no
//! key at all, and Live is off (`brainhost::serve_args`, `key_envs_for`).

use std::process::Child;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::applog::log;
use super::speech::{SpeechMsg, run};

/// The provider spec of the model Heffy runs itself.
pub const VENDOR: &str = "local";
pub const VISION_NAME: &str = "Qwen3-VL 2B";

/// A planner Heffy runs itself on this PC (`local:<model>`).
pub fn on_this_pc(provider: &str) -> bool {
    provider
        .split_once(':')
        .is_some_and(|(v, m)| v.trim().eq_ignore_ascii_case(VENDOR) && !m.trim().is_empty())
}

#[derive(Clone, Debug, PartialEq)]
pub enum OfflineReq {
    /// What would be downloaded for this language (`auto`: Windows').
    Plan { language: String },
    /// Download both (continuing a stopped download), then test.
    Install { speech: String },
    /// The runner and the vision model.
    Remove,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OfflineMsg {
    Plan {
        vision: String,
        speech: String,
        need: u64,
        total: u64,
        ready: bool,
        problem: Option<String>,
        /// A card the runner would use with room for the model (seconds a
        /// step), or not (about a minute a step); None from an older brain.
        fast: Option<bool>,
        card: String,
    },
    Step(String),
    Progress {
        done: u64,
        total: u64,
    },
    Ready {
        vision: String,
        speech: String,
        ms: f64,
        device: String,
    },
    Failed(String),
    Cancelled,
    Removed,
}

/// One output line of `offline`.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Vision(String),
    Speech(String),
    Need(u64, u64),
    /// `device fast|slow [card]`.
    Device(bool, String),
    Ready,
    Unavailable(String),
    Step(String),
    Progress(u64, u64),
    Tested(f64, String),
    Missing,
    Error(String),
}

fn spec_ok(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.len() <= 64
        && s.chars().all(|c| c.is_ascii_alphanumeric() || "-:._".contains(c))
}

pub fn parse_line(line: &str) -> Option<Line> {
    let l = line.trim();
    match l {
        "ready" => return Some(Line::Ready),
        "missing" => return Some(Line::Missing),
        _ => {}
    }
    let (head, rest) = l.split_once(' ')?;
    let rest = rest.trim();
    let two = || {
        let (a, b) = rest.split_once(' ')?;
        Some((a.trim().parse::<u64>().ok()?, b.trim().parse::<u64>().ok()?))
    };
    match head {
        "vision" if spec_ok(rest) => Some(Line::Vision(rest.into())),
        "speech" if spec_ok(rest) => Some(Line::Speech(rest.into())),
        "need" => two().map(|(a, b)| Line::Need(a, b)),
        "device" => {
            let (kind, card) = rest.split_once(' ').unwrap_or((rest, ""));
            let card: String = card
                .chars()
                .filter(|c| c.is_ascii_graphic() || *c == ' ')
                .take(80)
                .collect();
            match kind {
                "fast" => Some(Line::Device(true, card.trim().into())),
                "slow" => Some(Line::Device(false, card.trim().into())),
                _ => None,
            }
        }
        "progress" => two().filter(|(a, b)| a <= b).map(|(a, b)| Line::Progress(a, b)),
        "step" if matches!(rest, "vision" | "speech" | "test") => Some(Line::Step(rest.into())),
        "tested" => {
            let (ms, device) = rest.split_once(' ').unwrap_or((rest, "gpu"));
            let ms = ms.parse::<f64>().ok().filter(|m| m.is_finite() && *m >= 0.0)?;
            let device = if device.trim() == "cpu" { "cpu" } else { "gpu" };
            Some(Line::Tested(ms, device.into()))
        }
        "unavailable" => Some(Line::Unavailable(rest.into())),
        "error" => Some(Line::Error(rest.into())),
        _ => None,
    }
}

/// `offline` arguments: every value checked so it cannot become a flag.
pub fn args(req: &OfflineReq) -> Vec<String> {
    match req {
        OfflineReq::Plan { language } => {
            let mut a = vec!["offline".to_string(), "plan".into()];
            let lang = language.trim();
            if lang != "auto"
                && (2..=8).contains(&lang.len())
                && lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                a.push("--language".into());
                a.push(lang.into());
            }
            a
        }
        OfflineReq::Install { speech } => {
            let mut a = vec!["offline".to_string(), "install".into()];
            if spec_ok(speech) && super::speech::info(speech).is_some() {
                a.push("--speech".into());
                a.push(speech.clone());
            }
            a
        }
        OfflineReq::Remove => vec!["offline".into(), "remove".into()],
    }
}

/// Runs one request on the worker thread.
pub fn work(
    req: OfflineReq,
    running: &Mutex<Option<Child>>,
    cancelled: &AtomicBool,
    send: &dyn Fn(SpeechMsg),
) -> OfflineMsg {
    let a = args(&req);
    match req {
        OfflineReq::Plan { .. } => {
            let (mut vision, mut speech, mut need, mut total, mut ready, mut problem) =
                (String::new(), String::new(), 0, 0, false, None);
            let (mut fast, mut card) = (None, String::new());
            let r = run(&a, running, |l| match parse_line(l) {
                Some(Line::Vision(v)) => vision = v,
                Some(Line::Speech(s)) => speech = s,
                Some(Line::Need(n, t)) => (need, total) = (n, t),
                Some(Line::Device(f, c)) => (fast, card) = (Some(f), c),
                Some(Line::Ready) => ready = true,
                Some(Line::Unavailable(why)) => problem = Some(why),
                _ => {}
            });
            if let Err(e) = r {
                problem = Some(e);
            } else if problem.is_none() && (vision.is_empty() || speech.is_empty()) {
                problem = Some("This brain cannot run a model on this PC. Reinstall Heffy to get it.".into());
            }
            OfflineMsg::Plan {
                vision,
                speech,
                need,
                total,
                ready,
                problem,
                fast,
                card,
            }
        }
        OfflineReq::Install { speech } => {
            log("on this pc: install");
            let (mut tested, mut error, mut done) = (None, None, false);
            let r = run(&a, running, |l| match parse_line(l) {
                Some(Line::Step(s)) => send(SpeechMsg::Offline(OfflineMsg::Step(s))),
                Some(Line::Progress(d, t)) => send(SpeechMsg::Offline(OfflineMsg::Progress { done: d, total: t })),
                Some(Line::Tested(ms, device)) => tested = Some((ms, device)),
                Some(Line::Ready) => done = true,
                Some(Line::Error(why)) => error = Some(why),
                _ => {}
            });
            if cancelled.swap(false, Ordering::SeqCst) {
                // The partial files stay: the next download continues them.
                log("on this pc: download paused");
                return OfflineMsg::Cancelled;
            }
            match (r, error, tested, done) {
                (Ok(true), None, Some((ms, device)), true) => {
                    log(&format!("on this pc: ready, test {ms:.0} ms on the {device}"));
                    OfflineMsg::Ready {
                        vision: format!("{VENDOR}:qwen3-vl-2b"),
                        speech,
                        ms,
                        device,
                    }
                }
                (Err(e), _, _, _) | (_, Some(e), _, _) => {
                    log("on this pc: failed");
                    OfflineMsg::Failed(e)
                }
                _ => OfflineMsg::Failed("The download stopped. Press Download to continue where it stopped.".into()),
            }
        }
        OfflineReq::Remove => {
            let mut why = None;
            let r = run(&a, running, |l| {
                if let Some(Line::Error(e)) = parse_line(l) {
                    why = Some(e);
                }
            });
            match (r, why) {
                (Ok(true), None) => OfflineMsg::Removed,
                (Err(e), _) | (_, Some(e)) => OfflineMsg::Failed(e),
                _ => OfflineMsg::Failed("The model could not be removed.".into()),
            }
        }
    }
}

/// Megabytes, for the panel.
pub fn mb(bytes: u64) -> f64 {
    (bytes as f64 / 1_000_000.0).round()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_line_the_brain_prints() {
        assert_eq!(
            parse_line("vision qwen3-vl-2b"),
            Some(Line::Vision("qwen3-vl-2b".into()))
        );
        assert_eq!(parse_line("speech gigaam:v4"), Some(Line::Speech("gigaam:v4".into())));
        assert_eq!(
            parse_line("need 249421104 2206922152"),
            Some(Line::Need(249421104, 2206922152))
        );
        assert_eq!(parse_line("progress 10 20"), Some(Line::Progress(10, 20)));
        assert_eq!(parse_line("progress 30 20"), None);
        assert_eq!(parse_line("step test"), Some(Line::Step("test".into())));
        assert_eq!(parse_line("step rm -rf"), None);
        assert_eq!(parse_line("tested 812 gpu"), Some(Line::Tested(812.0, "gpu".into())));
        assert_eq!(parse_line("tested 9000 cpu"), Some(Line::Tested(9000.0, "cpu".into())));
        assert_eq!(
            parse_line("error No connection."),
            Some(Line::Error("No connection.".into()))
        );
        assert_eq!(parse_line("ready"), Some(Line::Ready));
        assert_eq!(
            parse_line("device fast NVIDIA GeForce RTX 3060"),
            Some(Line::Device(true, "NVIDIA GeForce RTX 3060".into()))
        );
        assert_eq!(parse_line("device slow"), Some(Line::Device(false, String::new())));
        assert_eq!(parse_line("device quick x"), None);
        assert_eq!(parse_line("vision --evil"), None);
    }

    #[test]
    fn arguments_never_become_flags() {
        assert_eq!(
            args(&OfflineReq::Plan { language: "ru".into() }),
            ["offline", "plan", "--language", "ru"]
        );
        assert_eq!(
            args(&OfflineReq::Plan {
                language: "auto".into()
            }),
            ["offline", "plan"]
        );
        assert_eq!(
            args(&OfflineReq::Plan {
                language: "--x y".into()
            }),
            ["offline", "plan"]
        );
        assert_eq!(
            args(&OfflineReq::Install {
                speech: "gigaam:v4".into()
            }),
            ["offline", "install", "--speech", "gigaam:v4"]
        );
        assert_eq!(
            args(&OfflineReq::Install { speech: "--no".into() }),
            ["offline", "install"]
        );
    }

    #[test]
    fn only_local_specs_are_on_this_pc() {
        assert!(on_this_pc("local:qwen3-vl-2b"));
        assert!(!on_this_pc("local:"));
        assert!(!on_this_pc("ollama:qwen3-vl:2b"));
        assert!(!on_this_pc("openrouter:local"));
    }
}
