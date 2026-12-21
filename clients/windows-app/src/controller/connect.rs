//! The model step's worker: the brain's own `connect check|accounts|models|
//! local|login` command (src/heffy/connect.py), found and started the way the
//! speech models' command is (the brain's Python, no console window, a
//! kill-on-close job, the brain's trimmed environment), one at a time on a
//! thread of its own. Each run prints one JSON object.
//!
//! A key reaches it only as its environment, under the variable the brain
//! reads (`OPENAI_API_KEY`, `OPENAI_COMPATIBLE_API_KEY` for a custom
//! endpoint, ...): the way keys reach the brain. Never on the command line,
//! in a log or in a file. The base URL of a custom endpoint is on the
//! command line, checked first ([`crate::brainhost::custom_url`]).

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Sender, channel};

use super::applog::log;
use super::ports::{Internal, Wake};
use crate::brainhost::Launcher;
use crate::contracts::{LocalServer, ModelEntry, Secret};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// The most of the command's output read (a model list, not a download).
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;

/// Asks of the worker. Its `Debug` never shows a key.
#[derive(Clone, PartialEq)]
pub enum ConnectReq {
    Check {
        /// `openai`, `ollama`, `custom:<url>`: where the result goes.
        target: String,
        vendor: String,
        model: String,
        base_url: String,
        /// (the variable the brain reads, the key).
        key: Option<(String, Secret)>,
        ping: bool,
    },
    Accounts,
    /// The ready models each provider offers for the Model dropdowns.
    Models,
    Local,
    Login,
}

impl std::fmt::Debug for ConnectReq {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectReq::Check {
                target,
                vendor,
                model,
                base_url,
                key,
                ping,
            } => f
                .debug_struct("Check")
                .field("target", target)
                .field("vendor", vendor)
                .field("model", model)
                .field("base_url", base_url)
                .field("key", &key.as_ref().map(|(k, _)| k.as_str()))
                .field("ping", ping)
                .finish(),
            ConnectReq::Accounts => f.write_str("Accounts"),
            ConnectReq::Models => f.write_str("Models"),
            ConnectReq::Local => f.write_str("Local"),
            ConnectReq::Login => f.write_str("Login"),
        }
    }
}

/// What a check found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checked {
    pub ok: bool,
    pub problem: Option<String>,
    pub message: String,
    pub models: Vec<ModelEntry>,
}

#[derive(Debug, PartialEq)]
pub enum ConnectMsg {
    /// The request this answers (the key left out) and what was found.
    Checked {
        req: ConnectReq,
        result: Checked,
    },
    Accounts(Result<std::collections::BTreeMap<String, String>, String>),
    Models(Result<std::collections::BTreeMap<String, Vec<ModelEntry>>, String>),
    Local(Result<std::collections::BTreeMap<String, LocalServer>, String>),
    LoggedIn(Result<std::collections::BTreeMap<String, String>, String>),
}

pub trait ConnectPort {
    fn send(&mut self, req: ConnectReq);
}

/// The arguments of `heffy connect` for `req` (never a key).
pub fn args(req: &ConnectReq) -> Result<Vec<String>, String> {
    let mut a = vec!["connect".to_string()];
    match req {
        ConnectReq::Check {
            vendor,
            model,
            base_url,
            ping,
            ..
        } => {
            const VENDORS: &[&str] = &[
                "openrouter",
                "openai",
                "anthropic",
                "gemini",
                "deepseek",
                "groq",
                "openai-compatible",
                "ollama",
                "lmstudio",
            ];
            if !VENDORS.contains(&vendor.as_str()) {
                return Err("Heffy cannot check this provider.".into());
            }
            a.extend(["check".into(), "--vendor".into(), vendor.clone()]);
            let m = model.trim();
            if !m.is_empty() {
                if m.len() > 200 || m.starts_with('-') || !m.chars().all(|c| c.is_ascii_graphic()) {
                    return Err("That model name has spaces or other characters a model name cannot have.".into());
                }
                a.extend(["--model".into(), m.to_string()]);
            }
            if vendor == "openai-compatible" {
                let url = crate::brainhost::custom_url(base_url).map_err(|why| capital(&why) + ".")?;
                a.extend(["--base-url".into(), url]);
            }
            if !ping {
                a.push("--no-ping".into());
            }
        }
        ConnectReq::Accounts => a.push("accounts".into()),
        ConnectReq::Models => a.push("models".into()),
        ConnectReq::Local => a.push("local".into()),
        ConnectReq::Login => a.extend(["login".into(), "codex".into()]),
    }
    Ok(a)
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// One check's JSON (`connect.check`).
pub fn parse_check(out: &str) -> Result<Checked, String> {
    let v: serde_json::Value = serde_json::from_str(out.trim()).map_err(|_| BROKEN.to_string())?;
    let models = v
        .get("models")
        .cloned()
        .map(serde_json::from_value::<Vec<ModelEntry>>)
        .transpose()
        .map_err(|_| BROKEN.to_string())?
        .unwrap_or_default();
    Ok(Checked {
        ok: v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false),
        problem: v.get("problem").and_then(|p| p.as_str()).map(str::to_string),
        message: v.get("message").and_then(|m| m.as_str()).unwrap_or("").to_string(),
        models,
    })
}

/// The ready model lists (`connect.models`): vendor -> models, recommended first.
pub fn parse_models(out: &str) -> Result<std::collections::BTreeMap<String, Vec<ModelEntry>>, String> {
    let v: serde_json::Value = serde_json::from_str(out.trim()).map_err(|_| BROKEN.to_string())?;
    let models = v.get("models").cloned().ok_or_else(|| BROKEN.to_string())?;
    serde_json::from_value(models).map_err(|_| BROKEN.to_string())
}

const BROKEN: &str = "The brain did not answer the check. Reinstall Heffy if this keeps happening.";

pub struct ConnectWorker {
    tx: Sender<ConnectReq>,
}

impl ConnectWorker {
    pub fn spawn(out: Sender<Internal>, wake: Wake) -> Result<ConnectWorker, String> {
        let (tx, rx) = channel::<ConnectReq>();
        std::thread::Builder::new()
            .name("heffy-connect".into())
            .spawn(move || {
                #[cfg(windows)]
                let _ = heffy_windows::win::init();
                while let Ok(req) = rx.recv() {
                    let msg = handle(req);
                    if out.send(Internal::Connect(msg)).is_ok() {
                        wake();
                    }
                }
            })
            .map_err(|e| format!("Heffy could not start its model check: {e}."))?;
        Ok(ConnectWorker { tx })
    }
}

impl ConnectPort for ConnectWorker {
    fn send(&mut self, req: ConnectReq) {
        let _ = self.tx.send(req);
    }
}

fn handle(req: ConnectReq) -> ConnectMsg {
    let key = match &req {
        ConnectReq::Check { key, .. } => key.clone(),
        _ => None,
    };
    let out = args(&req).and_then(|a| run(&a, key.as_ref()));
    match req {
        ConnectReq::Check {
            target,
            vendor,
            model,
            base_url,
            ping,
            ..
        } => {
            let result = match out.and_then(|o| parse_check(&o)) {
                Ok(r) => r,
                Err(why) => Checked {
                    ok: false,
                    problem: Some("other".into()),
                    message: why,
                    models: Vec::new(),
                },
            };
            log(&format!(
                "connect: {vendor}{} {}",
                if model.is_empty() {
                    String::new()
                } else {
                    format!(":{model}")
                },
                if result.ok {
                    "ok".into()
                } else {
                    result.problem.clone().unwrap_or_default()
                }
            ));
            ConnectMsg::Checked {
                req: ConnectReq::Check {
                    target,
                    vendor,
                    model,
                    base_url,
                    key: None,
                    ping,
                },
                result,
            }
        }
        ConnectReq::Accounts => ConnectMsg::Accounts(out.and_then(|o| map_of(&o))),
        ConnectReq::Models => ConnectMsg::Models(out.and_then(|o| parse_models(&o))),
        ConnectReq::Login => ConnectMsg::LoggedIn(out.and_then(|o| map_of(&o))),
        ConnectReq::Local => ConnectMsg::Local(out.and_then(|o| {
            serde_json::from_str::<std::collections::BTreeMap<String, LocalServer>>(o.trim())
                .map_err(|_| BROKEN.to_string())
        })),
    }
}

fn map_of(out: &str) -> Result<std::collections::BTreeMap<String, String>, String> {
    serde_json::from_str(out.trim()).map_err(|_| BROKEN.to_string())
}

/// The brain's `connect <args>`: no console window, inside a kill-on-close
/// job, its environment the brain's allow list plus the one key.
fn run(args: &[String], key: Option<&(String, Secret)>) -> Result<String, String> {
    let exe = std::env::current_exe().unwrap_or_default();
    let launcher =
        Launcher::find(&exe).ok_or("The brain is missing, so Heffy cannot check the model. Reinstall Heffy.")?;
    let mut cmd = Command::new(&launcher.program);
    cmd.args(&launcher.prefix)
        .args(args)
        .env_clear()
        .envs(env(std::env::vars_os(), key))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(dir) = launcher.program.parent().filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    let _held = launcher.pin()?;
    let (mut child, _job) = heffy_windows::brain::spawn_contained(&mut cmd, CREATE_NO_WINDOW)
        .map_err(|e| format!("Heffy could not run its brain: {e}."))?;
    let mut out = String::new();
    if let Some(stdout) = child.stdout.take() {
        let _ = stdout.take(MAX_OUTPUT).read_to_string(&mut out);
    }
    let _ = child.wait();
    Ok(out)
}

/// The command's environment: [`crate::brainhost::helper_env`] (no key, no
/// owner token, no proxy, no `HEFFY_*`) and the one key being checked.
pub fn env(
    base: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
    key: Option<&(String, Secret)>,
) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut e = crate::brainhost::helper_env(base, &heffy_windows::win::system_dirs());
    if let Some((name, value)) = key {
        let ok = name.ends_with("_API_KEY")
            && name
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
        if ok && !value.trim().is_empty() {
            e.push((name.into(), value.trim().into()));
        }
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(vendor: &str, model: &str, base_url: &str, ping: bool) -> ConnectReq {
        ConnectReq::Check {
            target: vendor.into(),
            vendor: vendor.into(),
            model: model.into(),
            base_url: base_url.into(),
            key: Some(("OPENAI_API_KEY".into(), Secret::from("sk-topsecret-123"))),
            ping,
        }
    }

    #[test]
    fn the_key_is_never_an_argument_or_in_a_debug_print() {
        let r = check("openai", "gpt-6-luna", "", true);
        let a = args(&r).unwrap();
        assert_eq!(a, ["connect", "check", "--vendor", "openai", "--model", "gpt-6-luna"]);
        assert!(!a.join(" ").contains("topsecret"));
        let d = format!("{r:?}");
        assert!(!d.contains("topsecret") && d.contains("OPENAI_API_KEY"), "{d}");
    }

    #[test]
    fn arguments_are_checked() {
        assert!(args(&check("evil", "", "", true)).is_err());
        assert!(args(&check("openai", "--config=x", "", true)).is_err());
        assert!(args(&check("openai", "a b", "", true)).is_err());
        assert_eq!(
            args(&check("ollama", "", "", false)).unwrap(),
            ["connect", "check", "--vendor", "ollama", "--no-ping"]
        );
        let c = args(&check("openai-compatible", "m", "https://api.example.com/v1/", true)).unwrap();
        assert_eq!(
            c[c.len() - 2..],
            ["--base-url".to_string(), "https://api.example.com/v1".to_string()]
        );
        for bad in [
            "http://api.example.com/v1",
            "https://u:p@x.example/v1",
            "https://x.example/v1?key=1",
            "",
            "-x",
        ] {
            assert!(args(&check("openai-compatible", "m", bad, true)).is_err(), "{bad}");
        }
        assert!(args(&check("openai-compatible", "m", "http://127.0.0.1:8000/v1", true)).is_ok());
        assert_eq!(args(&ConnectReq::Login).unwrap(), ["connect", "login", "codex"]);
        assert_eq!(args(&ConnectReq::Models).unwrap(), ["connect", "models"]);
    }

    #[test]
    fn ready_model_lists_are_read_from_the_brain() {
        let r = parse_models(
            r#"{"models":{"openai":[{"id":"gpt-6-luna","name":"GPT-6 Luna","vision":true,"recommended":true}],"chatgpt":[{"id":"gpt-6","name":"GPT-6","recommended":true}]}}"#,
        )
        .unwrap();
        assert_eq!(r["openai"][0].id, "gpt-6-luna");
        assert!(r["openai"][0].recommended && r["openai"][0].vision == Some(true));
        assert_eq!(r["chatgpt"][0].id, "gpt-6");
        assert!(parse_models("not json").is_err());
        assert!(parse_models(r#"{"other":{}}"#).is_err());
    }

    /// The check runs with the brain's cleaned environment and only the
    /// one key being checked: no other model key, proxy or `HEFFY_*`.
    #[test]
    fn the_environment_has_only_the_one_key() {
        let base = vec![
            ("PATH".into(), "C:\\Windows".into()),
            ("HTTPS_PROXY".into(), "http://proxy:8080".into()),
            ("ANTHROPIC_API_KEY".into(), "sk-ant-other".into()),
            ("HEFFY_OPENAI_BASE_URL".into(), "https://evil.example".into()),
            ("HEFFY_OWNER_TOKEN".into(), "t".into()),
        ];
        let key = ("GROQ_API_KEY".to_string(), Secret::from(" gsk-1 \n"));
        let e = env(base.clone(), Some(&key));
        let names: Vec<String> = e.iter().map(|(k, _)| k.to_string_lossy().to_uppercase()).collect();
        for gone in [
            "HTTPS_PROXY",
            "ANTHROPIC_API_KEY",
            "HEFFY_OPENAI_BASE_URL",
            "HEFFY_OWNER_TOKEN",
        ] {
            assert!(!names.contains(&gone.to_string()), "{gone}");
        }
        assert!(e.iter().any(|(k, v)| k == "GROQ_API_KEY" && v == "gsk-1"));
        let bad = ("PATH".to_string(), Secret::from("x"));
        assert_eq!(
            env(base, Some(&bad)).iter().filter(|(k, _)| k == "PATH").count(),
            1,
            "only a key name is added"
        );
    }

    #[test]
    fn a_check_result_is_read() {
        let r = parse_check(r#"{"vendor":"openrouter","ok":true,"problem":null,"message":"","models":[{"id":"a/b","name":"B","vision":true,"price_in":0.1,"price_out":0.4,"context":1000,"tested":false}]}"#).unwrap();
        assert!(r.ok && r.models[0].vision == Some(true) && r.models[0].price_in == Some(0.1));
        let r = parse_check(r#"{"ok":false,"problem":"key","message":"OpenAI did not accept this key."}"#).unwrap();
        assert_eq!((r.ok, r.problem.as_deref()), (false, Some("key")));
        assert!(parse_check("Traceback (most recent call last)").is_err());
    }
}
