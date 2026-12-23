//! The model step in the controller: connect a model and keep it connected.
//! A child of `state`, so it works on the controller's own fields.
//!
//! - A check (`UiAction::ConnectCheck`) runs the brain's `connect check` on
//!   the worker ([`ConnectReq`]). A key typed for it stays in memory here
//!   until the result: saved in Credential Manager only when the check
//!   passed, then the planner switches to the checked model and the brain
//!   restarts with it.
//! - The ChatGPT plan: `connect accounts` says whether Codex is signed in;
//!   `connect login` runs `codex login`; `UseSubscription` picks it.
//! - `connect models` brings the ready models each provider offers (the
//!   brain's `providers.MODEL_CHOICES`; the ChatGPT plan's own list from
//!   Codex), which the Model dropdowns in setup and Settings show.
//! - On this PC: `connect local` finds Ollama and LM Studio and their
//!   models. A brain whose planner is on this PC is checked against it, so
//!   "Ready" never stands for a server that is not running.
//! - `view.connect.needed` says why no model can run: the panel then shows
//!   one button, "Connect a brain".

use super::*;
use crate::brainhost::{custom_key_env, custom_url, is_custom, key_env, missing_key_line};
use crate::contracts::{CheckView, CustomProvider, Secret};

/// Vendors a person connects with a key of their own.
const KEY_VENDORS: &[&str] = &["openrouter", "openai", "anthropic", "gemini", "deepseek", "groq"];
const LOCAL_VENDORS: &[&str] = &["ollama", "lmstudio"];

pub(super) fn vendor_of(spec: &str) -> String {
    spec.split_once(':')
        .map_or(spec, |(v, _)| v)
        .trim()
        .to_ascii_lowercase()
}

fn model_of(spec: &str) -> &str {
    spec.split_once(':').map_or("", |(_, m)| m.trim())
}

fn name_of(vendor: &str) -> &str {
    match vendor {
        "openrouter" => "OpenRouter",
        "openai" => "OpenAI",
        "anthropic" => "Anthropic",
        "gemini" => "Gemini",
        "deepseek" => "DeepSeek",
        "groq" => "Groq",
        "ollama" => "Ollama",
        "lmstudio" => "LM Studio",
        "openai-compatible" => "The custom provider",
        "chatgpt" | "codex" => "ChatGPT",
        other => other,
    }
}

/// The target a check's result is kept under.
pub(super) fn target_of(vendor: &str, base_url: &str) -> String {
    if vendor == "openai-compatible" {
        format!("custom:{}", base_url.trim().trim_end_matches('/'))
    } else {
        vendor.to_string()
    }
}

impl Controller {
    pub(super) fn on_connect_action(&mut self, a: UiAction) {
        match a {
            UiAction::ConnectCheck {
                vendor,
                model,
                key,
                base_url,
                name,
                ping,
            } => self.connect_check(vendor, model, key, base_url, name, ping),
            UiAction::ConnectAccounts => self.connect_probe(ConnectReq::Accounts, "accounts"),
            UiAction::ConnectLocal => self.connect_probe(ConnectReq::Local, "local"),
            UiAction::ConnectLogin => self.connect_probe(ConnectReq::Login, "login"),
            UiAction::UseSubscription { model } => self.use_subscription(&model),
            UiAction::RemoveCustom { base_url } => self.remove_custom(&base_url),
            UiAction::OpenConnect => {
                self.probe_model_step();
                self.page(Effect::ShowConnect);
            }
            _ => {}
        }
    }

    /// What the model step shows when it opens: the sign-ins and the
    /// servers on this PC, found again.
    pub(super) fn probe_model_step(&mut self) {
        self.connect_probe(ConnectReq::Accounts, "accounts");
        self.connect_probe(ConnectReq::Models, "models");
        self.connect_probe(ConnectReq::Local, "local");
    }

    fn connect_probe(&mut self, req: ConnectReq, what: &str) {
        if self.view.connect.busy.iter().any(|b| b == what) {
            return;
        }
        self.view.connect.busy.push(what.into());
        self.ports.connect.send(req);
    }

    fn check_result(&mut self, target: &str, model: &str, problem: &str, message: String) {
        self.view.connect.checks.insert(
            target.into(),
            CheckView {
                target: target.into(),
                model: model.into(),
                ok: false,
                problem: Some(problem.into()),
                message,
                pinged: false,
            },
        );
    }

    fn connect_check(
        &mut self,
        vendor: String,
        model: String,
        key: Option<Secret>,
        base_url: String,
        name: String,
        ping: bool,
    ) {
        let vendor = vendor.trim().to_ascii_lowercase();
        let model = model.trim().to_string();
        let switching = ping && !model.is_empty();
        if (switching || key.is_some()) && self.busy() {
            self.refuse("the model");
            return;
        }
        let custom = vendor == "openai-compatible";
        let url = if custom {
            match custom_url(&base_url) {
                Ok(u) => u,
                Err(why) => {
                    let target = target_of(&vendor, &base_url);
                    self.check_result(&target, &model, "url", capitalised(&why) + ".");
                    return;
                }
            }
        } else {
            String::new()
        };
        let target = target_of(&vendor, &url);
        if !(custom || KEY_VENDORS.contains(&vendor.as_str()) || LOCAL_VENDORS.contains(&vendor.as_str())) {
            self.check_result(&target, &model, "other", format!("Heffy cannot connect {vendor}."));
            return;
        }
        if self.view.connect.busy.contains(&target) {
            return;
        }
        // Where the key is kept, and the variable the brain reads it from.
        let stored = if custom {
            Some(custom_key_env(&url))
        } else {
            key_env(&vendor).map(str::to_string)
        };
        let var = if custom {
            Some(crate::brainhost::CUSTOM_KEY_NAME.to_string())
        } else {
            stored.clone()
        };
        let typed = key.filter(|k| !k.trim().is_empty());
        let value = match (&typed, &stored) {
            (Some(k), _) => Some(k.clone()),
            (None, Some(env)) => self.ports.keys.get(env).map(Secret::from),
            _ => None,
        };
        if KEY_VENDORS.contains(&vendor.as_str()) && value.is_none() {
            self.check_result(
                &target,
                &model,
                "key",
                format!("Paste your {} key first.", name_of(&vendor)),
            );
            return;
        }
        match typed {
            Some(k) => {
                self.connect_typed.insert(target.clone(), k);
            }
            None => {
                self.connect_typed.remove(&target);
            }
        }
        if custom {
            self.connect_names
                .insert(target.clone(), name.trim().chars().take(60).collect());
        }
        self.view.connect.checks.remove(&target);
        self.view.connect.busy.push(target.clone());
        self.ports.connect.send(ConnectReq::Check {
            target,
            vendor,
            model,
            base_url: url,
            key: var.zip(value),
            ping,
        });
    }

    pub(super) fn on_connect(&mut self, m: ConnectMsg) {
        match m {
            ConnectMsg::Checked {
                req:
                    ConnectReq::Check {
                        target,
                        vendor,
                        model,
                        base_url,
                        ping,
                        ..
                    },
                result,
            } => {
                self.view.connect.busy.retain(|b| b != &target);
                let typed = self.connect_typed.remove(&target);
                let name = self.connect_names.remove(&target).unwrap_or_default();
                if !result.models.is_empty() || result.ok {
                    self.view.connect.models.insert(target.clone(), result.models.clone());
                }
                let pinged = result.ok && ping && !model.is_empty();
                self.view.connect.checks.insert(
                    target.clone(),
                    CheckView {
                        target: target.clone(),
                        model: model.clone(),
                        ok: result.ok,
                        problem: result.problem.clone(),
                        message: result.message.clone(),
                        pinged,
                    },
                );
                if !pinged {
                    return;
                }
                if self.busy() {
                    // The agent started meanwhile: nothing changes under it.
                    self.refuse("the model");
                    return;
                }
                if let Some(k) = typed {
                    let env = if vendor == "openai-compatible" {
                        custom_key_env(&base_url)
                    } else {
                        key_env(&vendor).unwrap_or_default().to_string()
                    };
                    let r = self.ports.keys.set(&env, &k);
                    if let Err(e) = r {
                        self.check_result(
                            &target,
                            &model,
                            "other",
                            format!("The key works, but Windows did not save it: {e}"),
                        );
                        return;
                    }
                    self.view.keys = self.ports.keys.status();
                    log(&format!(
                        "key {} saved after a check",
                        if vendor == "openai-compatible" {
                            "of a custom provider"
                        } else {
                            env.as_str()
                        }
                    ));
                }
                let mut s = self.settings.clone();
                let before = (s.provider.clone(), s.provider_base_url.clone());
                if vendor == "openai-compatible" {
                    s.provider = format!("openai-compatible:{model}");
                    s.provider_base_url = base_url.clone();
                    let entry = CustomProvider {
                        name: if name.is_empty() { host_of(&base_url) } else { name },
                        base_url: base_url.clone(),
                        model: model.clone(),
                    };
                    match s.custom_providers.iter_mut().find(|c| c.base_url == base_url) {
                        Some(c) => *c = entry,
                        None => s.custom_providers.push(entry),
                    }
                } else {
                    s.provider = format!("{vendor}:{model}");
                }
                self.view.connect.verified = Some(s.provider.clone());
                self.view.connect.needed = None;
                log(&format!(
                    "model step: switched to {}",
                    if vendor == "openai-compatible" {
                        "a custom provider"
                    } else {
                        s.provider.as_str()
                    }
                ));
                let same = before == (s.provider.clone(), s.provider_base_url.clone());
                self.save_settings(s);
                self.refresh_custom_keys();
                if same {
                    // Same model, a new key: the brain reads keys at start.
                    self.brain_failures = 0;
                    self.reconnect_if_running();
                }
            }
            ConnectMsg::Checked { .. } => {}
            ConnectMsg::Accounts(r) | ConnectMsg::LoggedIn(r) => {
                self.view.connect.busy.retain(|b| b != "accounts" && b != "login");
                match r {
                    Ok(map) => {
                        self.view.connect.accounts = map;
                        self.view.connect.error = None;
                        let s = self.settings.provider.clone();
                        if matches!(vendor_of(&s).as_str(), "chatgpt" | "codex") {
                            if self.signed_in() {
                                self.view.connect.verified = Some(s);
                            } else {
                                self.view.connect.needed = Some(signin_line(&self.view.connect.accounts));
                            }
                        }
                        if self.signed_in() && !self.has_live_codex_models() {
                            self.connect_probe(ConnectReq::Models, "models");
                        }
                    }
                    Err(e) => self.view.connect.error = Some(e),
                }
            }
            ConnectMsg::Models(r) => {
                self.view.connect.busy.retain(|b| b != "models");
                match r {
                    Ok(map) => {
                        self.view.connect.provider_models = map;
                        self.view.connect.error = None;
                    }
                    Err(e) => self.view.connect.error = Some(e),
                }
            }
            ConnectMsg::Local(r) => {
                self.view.connect.busy.retain(|b| b != "local");
                match r {
                    Ok(map) => {
                        self.view.connect.local = map;
                        self.view.connect.error = None;
                        self.judge_local();
                    }
                    Err(e) => self.view.connect.error = Some(e),
                }
            }
        }
    }

    fn has_live_codex_models(&self) -> bool {
        self.view
            .connect
            .provider_models
            .get("chatgpt")
            .is_some_and(|rows| rows.iter().any(|m| m.recommended && !m.id.is_empty()))
    }

    fn signed_in(&self) -> bool {
        self.view
            .connect
            .accounts
            .get("codex")
            .is_some_and(|s| s == "signed-in")
    }

    fn use_subscription(&mut self, model: &str) {
        if self.busy() {
            self.refuse("the model");
            return;
        }
        if !self.signed_in() {
            self.view.connect.needed = Some(signin_line(&self.view.connect.accounts));
            return;
        }
        let model = model.trim();
        let model = if model.is_empty() {
            self.view
                .connect
                .provider_models
                .get("chatgpt")
                .and_then(|rows| rows.iter().find(|m| m.recommended && !m.id.is_empty()))
                .map(|m| m.id.clone())
                .unwrap_or_default()
        } else {
            model.to_string()
        };
        let model = model.as_str();
        if model.len() > 100 || !model.chars().all(|c| c.is_ascii_graphic()) || model.starts_with('-') {
            self.notice("That model name has spaces or other characters a model name cannot have.");
            return;
        }
        let mut s = self.settings.clone();
        s.provider = format!("chatgpt:{model}");
        self.view.connect.verified = Some(s.provider.clone());
        self.view.connect.needed = None;
        log("model step: switched to the ChatGPT plan");
        self.save_settings(s);
    }

    fn remove_custom(&mut self, base_url: &str) {
        if self.busy() {
            self.refuse("API keys");
            return;
        }
        let url = base_url.trim().trim_end_matches('/').to_string();
        let _ = self.ports.keys.delete(&custom_key_env(&url));
        let mut s = self.settings.clone();
        s.custom_providers.retain(|c| c.base_url.trim_end_matches('/') != url);
        if is_custom(&s.provider) && s.provider_base_url.trim_end_matches('/') == url {
            s.provider = String::new();
            s.provider_base_url = String::new();
        }
        self.view.connect.models.remove(&target_of("openai-compatible", &url));
        self.view.connect.checks.remove(&target_of("openai-compatible", &url));
        self.save_settings(s);
        self.refresh_custom_keys();
    }

    /// Which custom endpoints have a key saved (the page cannot know: the
    /// key's name is made from its address).
    pub(super) fn refresh_custom_keys(&mut self) {
        let urls: Vec<String> = self
            .settings
            .custom_providers
            .iter()
            .map(|c| c.base_url.clone())
            .collect();
        self.view.connect.custom_keys = urls
            .into_iter()
            .filter(|u| self.ports.keys.get(&custom_key_env(u)).is_some())
            .collect();
    }

    /// Why no model can run with these settings and keys, before the brain
    /// even starts; None when nothing is missing that Heffy can see.
    pub(super) fn model_needed(&self, s: &Settings, keys: &[(String, String)]) -> Option<String> {
        let vendor = vendor_of(&s.provider);
        if s.provider.trim().is_empty() {
            return Some("No model is connected yet.".into());
        }
        if vendor == "fake" && matches!(effective_mode(s).0, Mode::Drive | Mode::Background) {
            return Some("The Demo model only shows what it would do. Pick a real model to run tasks.".into());
        }
        if let Some(line) = missing_key_line(&s.provider, keys) {
            return Some(line);
        }
        if matches!(vendor.as_str(), "chatgpt" | "codex") && !self.view.connect.accounts.is_empty() && !self.signed_in()
        {
            return Some(signin_line(&self.view.connect.accounts));
        }
        None
    }

    /// A planner on this PC: its server runs and has the model, or the
    /// panel says what to do (Ollama or LM Studio closed, model removed).
    fn judge_local(&mut self) {
        let spec = self.settings.provider.clone();
        let vendor = vendor_of(&spec);
        if !LOCAL_VENDORS.contains(&vendor.as_str()) {
            return;
        }
        let name = name_of(&vendor);
        let model = model_of(&spec);
        self.view.connect.needed = match self.view.connect.local.get(&vendor) {
            Some(srv) if !srv.running => Some(format!("{name} is not running on this PC. Start it, then press Retry.")),
            Some(srv) if !model.is_empty() && !srv.models.iter().any(|m| m.id == model) => Some(format!(
                "{name} does not have the model {model}. Download it in {name}, or pick another model."
            )),
            Some(_) => None,
            None => self.view.connect.needed.take(),
        };
    }

    /// Called by `connect()`: what is missing now, and a fresh look at the
    /// server on this PC when the planner runs there.
    pub(super) fn note_model_needed(&mut self, s: &Settings, keys: &[(String, String)]) {
        self.view.connect.needed = self.model_needed(s, keys);
        if self.view.connect.needed.is_none() && LOCAL_VENDORS.contains(&vendor_of(&s.provider).as_str()) {
            self.connect_probe(ConnectReq::Local, "local");
        }
        if self.view.connect.needed.is_none()
            && matches!(vendor_of(&s.provider).as_str(), "chatgpt" | "codex")
            && self.view.connect.accounts.is_empty()
        {
            self.connect_probe(ConnectReq::Accounts, "accounts");
        }
    }
}

fn host_of(url: &str) -> String {
    url.split_once("://")
        .map_or(url, |(_, r)| r)
        .split('/')
        .next()
        .unwrap_or(url)
        .to_string()
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

fn signin_line(accounts: &std::collections::BTreeMap<String, String>) -> String {
    match accounts.get("codex").map(String::as_str) {
        Some("missing") => {
            "The ChatGPT plan needs the Codex app from OpenAI on this PC. Install it, then sign in.".into()
        }
        Some("api-key-only") => {
            "Codex is signed in with an API key, not your ChatGPT plan. Sign in with ChatGPT.".into()
        }
        _ => "Codex is not signed in to your ChatGPT plan. Sign in to use it.".into(),
    }
}
