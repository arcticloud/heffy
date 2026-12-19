//! "Keep it on this PC" in the controller (a child of `state`, so it works
//! on the controller's own fields). The worker side is `offline.rs`.
//!
//! - Settings and onboarding ask for the plan when they open: which speech
//!   model fits the person's language and how much is still to download.
//! - Download runs on the speech-model worker under the marker
//!   [`ON_THIS_PC`], so no speech model is fetched or removed beside it.
//! - Only a passed test switches Heffy: the planner becomes `local:<model>`,
//!   speech the model on this PC, the safety check the offline one and the
//!   voice the Windows one. `brainhost` keeps keys and cloud speech away
//!   from such a brain, and `set_live` keeps Live off.

use super::*;
use crate::controller::offline::{self, OfflineMsg, OfflineReq, VISION_NAME, mb};

/// What `Models::installing` / `removing` hold while this runs.
pub(super) const ON_THIS_PC: &str = "on-this-pc";

/// A settings change that leaves the planner on this PC keeps everything
/// else here too: the brain Heffy starts itself (only it checks the model's
/// files, and a brain the user started may run a cloud model), the offline
/// safety check, the Windows voice and, when a
/// speech model is on this PC, speech recognition on it (a cloud one would
/// leave the brain with no speech at all: it gets `--stt off`).
/// `ready`: the speech models that are downloaded (and not being removed);
/// `fallback`: the one the plan picked for the person's language. The model
/// in use, then the plan's, then any other one that is here.
pub(super) fn keep_local(s: &mut Settings, ready: &[String], fallback: &str) {
    let installed = |m: &str| ready.iter().any(|r| r == m);
    if !offline::on_this_pc(&s.provider) {
        return;
    }
    s.auto_start_brain = true;
    s.decider = "local".into();
    s.voice_engine = "system".into();
    // Speech on this PC means a model Heffy runs itself. Any other name is a
    // server (`custom-stt:`, `whisper-local:`), and one on 127.0.0.1 may send
    // the voice on, so it does not stay. [G1]
    let own = s.voice_local
        && s.speech_model
            .as_deref()
            .is_some_and(|m| crate::controller::speech::info(m).is_some());
    if !own {
        s.voice_local = false;
        let here = s
            .speech_model
            .clone()
            .filter(|m| installed(m))
            .or_else(|| Some(fallback.to_string()).filter(|m| !m.is_empty() && installed(m)))
            .or_else(|| ready.first().cloned());
        if let Some(m) = here {
            s.voice_local = true;
            s.speech_model = Some(m);
        } else {
            s.speech_model = None;
        }
    }
}

impl Controller {
    pub(super) fn on_this_pc_action(&mut self, a: UiAction) {
        match a {
            UiAction::OnThisPcPlan => self.on_this_pc_plan(),
            UiAction::KeepOnThisPc => self.keep_on_this_pc(),
            UiAction::CancelOnThisPc => {
                if self.models.repair_install.take().is_some() {
                    // Still waiting for the brain to let go: nothing runs yet.
                    self.trace("on_this_pc_cancel".into());
                    self.on_offline(OfflineMsg::Cancelled);
                    return;
                }
                if self.models.installing.as_deref() == Some(ON_THIS_PC) {
                    self.trace("on_this_pc_cancel".into());
                    self.ports.speech_models.send(SpeechReq::Cancel);
                }
            }
            UiAction::RemoveOnThisPc => self.remove_on_this_pc(),
            _ => {}
        }
    }

    /// Asks what would be downloaded (not while something is downloaded or
    /// removed: the worker runs one request at a time).
    pub(super) fn on_this_pc_plan(&mut self) {
        if self.models.on_this_pc_plan || self.models.installing.is_some() || self.models.removing.is_some() {
            return;
        }
        self.models.on_this_pc_plan = true;
        let v = &mut self.view.on_this_pc;
        v.vision_name = VISION_NAME.into();
        if v.state.is_empty() || v.state == "missing" && v.speech.is_empty() {
            v.state = "checking".into();
        }
        let language = self.settings.voice_language.clone();
        self.ports
            .speech_models
            .send(SpeechReq::Offline(OfflineReq::Plan { language }));
    }

    fn keep_on_this_pc(&mut self) {
        if self.busy() {
            self.refuse("the model");
            return;
        }
        if self.models.installing.is_some() || self.models.removing.is_some() {
            if self.models.installing.as_deref() != Some(ON_THIS_PC) {
                self.notice("Wait for the speech model being downloaded or removed first.");
            }
            return;
        }
        let v = &self.view.on_this_pc;
        if v.state == "unavailable" {
            let why = v
                .error
                .clone()
                .unwrap_or_else(|| "This PC cannot run the model.".into());
            self.notice(why);
            return;
        }
        if v.speech.is_empty() {
            // The plan has not come yet: it decides the speech model.
            self.on_this_pc_plan();
            return;
        }
        let speech = v.speech.clone();
        let mut waits_for_brain = false;
        if offline::on_this_pc(&self.settings.provider) {
            // The model in use has files that are gone or damaged: repair it.
            // The brain that holds them lets go first, and starts again when
            // the download and the test are over (`end_repair`).
            self.models.repairing = true;
            self.close_session();
            self.brain_owned = false;
            self.conn = Conn::Off;
            self.ports.brain.send(BrainReq::Stop);
            waits_for_brain = true;
            self.view.brain = BrainView {
                state: BrainState::Stopped,
                detail: Some("Repairing the model on this PC.".into()),
            };
        }
        self.models.installing = Some(ON_THIS_PC.into());
        let v = &mut self.view.on_this_pc;
        v.state = "downloading".into();
        v.step = "vision".into();
        v.error = None;
        v.test_ms = None;
        v.done_mb = (v.total_mb - v.need_mb).max(0.0);
        self.trace(format!("on_this_pc_install:{speech}"));
        if waits_for_brain {
            // The brain holds the files shut until it is gone: the download
            // would meet "access denied". It starts on `Internal::BrainStopped`.
            self.models.repair_install = Some(speech);
        } else {
            self.ports
                .speech_models
                .send(SpeechReq::Offline(OfflineReq::Install { speech }));
        }
    }

    fn remove_on_this_pc(&mut self) {
        if offline::on_this_pc(&self.settings.provider) {
            self.notice("Heffy uses the model on this PC now. Pick another brain in Settings, then remove it.");
            return;
        }
        if self.models.installing.is_some() || self.models.removing.is_some() {
            self.notice("Wait for the speech model being downloaded or removed first.");
            return;
        }
        self.models.removing = Some(ON_THIS_PC.into());
        self.view.on_this_pc.state = "removing".into();
        self.view.on_this_pc.error = None;
        self.trace("on_this_pc_remove".into());
        self.ports.speech_models.send(SpeechReq::Offline(OfflineReq::Remove));
    }

    /// A repair is over, well or not: the brain starts again.
    fn end_repair(&mut self) {
        if std::mem::take(&mut self.models.repairing) {
            self.brain_failures = 0;
            self.connect();
        }
    }

    pub(super) fn on_offline(&mut self, m: OfflineMsg) {
        let active = offline::on_this_pc(&self.settings.provider);
        match m {
            OfflineMsg::Plan {
                vision: _,
                speech,
                need,
                total,
                ready,
                problem,
                fast,
                card,
            } => {
                self.models.on_this_pc_plan = false;
                let busy = self.models.installing.as_deref() == Some(ON_THIS_PC)
                    || self.models.removing.as_deref() == Some(ON_THIS_PC);
                let v = &mut self.view.on_this_pc;
                v.vision_name = VISION_NAME.into();
                v.speech_name = crate::controller::speech::info(&speech)
                    .map(|i| i.name.to_string())
                    .unwrap_or_default();
                v.speech = speech;
                v.need_mb = mb(need);
                v.total_mb = mb(total);
                v.speed = match fast {
                    Some(true) => "fast",
                    Some(false) => "slow",
                    None => "",
                }
                .into();
                v.card = card;
                if !busy {
                    v.state = match (&problem, ready, active) {
                        (Some(_), _, _) => "unavailable",
                        (None, true, true) => "ready",
                        (None, true, false) => "downloaded",
                        (None, false, _) => "missing",
                    }
                    .into();
                }
                if let Some(p) = problem {
                    v.error = Some(short(&p));
                }
                self.trace(format!("on_this_pc_plan:{}", self.view.on_this_pc.state));
                if active && !ready {
                    self.view.connect.needed = Some(
                        "The model on this PC is not fully downloaded. Open Settings > Models and press Repair.".into(),
                    );
                }
            }
            OfflineMsg::Step(step) => {
                if self.models.installing.as_deref() == Some(ON_THIS_PC) {
                    let v = &mut self.view.on_this_pc;
                    v.state = if step == "test" { "testing" } else { "downloading" }.into();
                    v.step = step;
                }
            }
            OfflineMsg::Progress { done, total } => {
                if self.models.installing.as_deref() == Some(ON_THIS_PC) {
                    let v = &mut self.view.on_this_pc;
                    v.done_mb = mb(done);
                    v.total_mb = mb(total);
                }
            }
            OfflineMsg::Ready {
                vision,
                speech,
                ms,
                device,
            } => {
                self.models.installing = None;
                self.trace(format!("on_this_pc_ready:{device}"));
                if self.busy() {
                    // The switch restarts the brain: not in the middle of a
                    // task. The button switches once it is over.
                    log("on this pc: passed the test, not switched while the agent acts");
                    let v = &mut self.view.on_this_pc;
                    v.state = "downloaded".into();
                    v.step.clear();
                    v.need_mb = 0.0;
                    v.done_mb = v.total_mb;
                    v.test_ms = Some(ms);
                    v.device = device;
                    v.error = Some(
                        "It passed the test, but Heffy was doing a task, so it did not switch. Press the button again when the task is over."
                            .into(),
                    );
                    self.check_models();
                    return;
                }
                let v = &mut self.view.on_this_pc;
                v.state = "ready".into();
                v.step.clear();
                v.need_mb = 0.0;
                v.done_mb = v.total_mb;
                v.test_ms = Some(ms);
                v.device = device;
                v.error = None;
                v.active = true;
                let mut s = self.settings.clone();
                s.provider = vision;
                s.provider_base_url = String::new();
                s.voice_local = true;
                s.speech_model = Some(speech);
                self.view.connect.verified = Some(s.provider.clone());
                self.view.connect.needed = None;
                log(&format!("on this pc: switched to {}", s.provider));
                self.save_settings(s);
                self.end_repair();
                // The speech model it brought shows as downloaded.
                self.check_models();
            }
            OfflineMsg::Failed(why) => {
                self.trace("on_this_pc_failed".into());
                log(&format!("on this pc: {}", short(&why)));
                let removing = self.models.removing.as_deref() == Some(ON_THIS_PC);
                self.models.installing = None;
                self.models.removing = None;
                let v = &mut self.view.on_this_pc;
                v.step.clear();
                v.state = "missing".into();
                v.error = Some(if removing {
                    format!("Not removed: {}", short(&why))
                } else {
                    short(&why)
                });
                self.end_repair();
                self.on_this_pc_plan();
            }
            OfflineMsg::Cancelled => {
                self.trace("on_this_pc_paused".into());
                self.models.installing = None;
                let v = &mut self.view.on_this_pc;
                v.step.clear();
                v.state = "missing".into();
                self.end_repair();
                self.on_this_pc_plan();
            }
            OfflineMsg::Removed => {
                self.trace("on_this_pc_removed".into());
                self.models.removing = None;
                self.view.on_this_pc.state = "missing".into();
                self.view.on_this_pc.test_ms = None;
                self.on_this_pc_plan();
            }
        }
    }
}
