//! Built-in updates, the controller's part (the rules are in `crate::update`).
//!
//! "Check for updates" (Settings > About, the tray) and the automatic daily
//! check ask the brain; a verified newer release is downloaded into the
//! private updates folder with its signed manifest; the panel then says it
//! is ready, with Restart. After a restart the kept download is verified
//! again before it is offered. It installs when the person quits, or at once
//! on Restart. Heffy never quits or restarts by itself, never installs while
//! the agent acts, and does nothing about updates while it runs as
//! administrator.

use std::path::PathBuf;
use std::time::Instant;

use super::{Controller, Effect, applog::log, now_unix};
use crate::contracts::{UiAction, UpdateView};
use crate::update::retry::{self, ErrorClass, Stage};
use crate::update::{self, Folder, Offer, Outcome, Staged, UpdateMsg, UpdateReq};

/// Writes one attempt's result to `%LOCALAPPDATA%\Heffy\update-result.json`:
/// the stage, its real attempt number, the class, the versions, when the
/// stage started and when the attempt ended.
fn record(local: &std::path::Path, stage: Stage, started: f64, a: &retry::AttemptRecord) {
    let attempt = retry::Attempt {
        stage: stage.as_str(),
        attempt: a.attempt,
        error_class: if a.ok { "" } else { a.class.as_str() },
        ok: a.ok,
        message: a.message.clone(),
        current: CURRENT.to_string(),
        version: a.version.clone(),
        started,
        at: a.at,
    };
    let declined = !a.ok && matches!(a.class, ErrorClass::UacDeclined | ErrorClass::MsiCancelled);
    let reason = if a.ok {
        if stage == Stage::Install { "updated" } else { "ok" }
    } else if a.class == ErrorClass::MsiCancelled {
        "msi_cancelled"
    } else if declined {
        "declined"
    } else {
        a.class.as_str()
    };
    let meta = retry::RecordMeta {
        reason: reason.into(),
        verified_signature: a.verified_signature,
        verified_sha256: a.verified_sha256,
        verified_size: a.verified_size,
        reboot: a.ok && stage == Stage::Install && a.message.contains("3010"),
        declined,
    };
    if let Err(e) = retry::record_update_result_with(local, &attempt, &meta) {
        log(&format!("update: could not write the result file ({e})"));
    }
}

/// A failure the controller hit itself (the folder, the kept files, the
/// installer): it counts as the next attempt after the brain's, with its own
/// time, so the diagnostics never show the stage as untouched.
fn record_failed(local: &std::path::Path, stage: Stage, started: f64, version: &str, after: usize, message: &str) {
    record(
        local,
        stage,
        started,
        &retry::AttemptRecord {
            attempt: after + 1,
            ok: false,
            class: retry::classify(message),
            message: message.to_string(),
            version: version.to_string(),
            at: now_unix(),
            verified_signature: false,
            verified_sha256: false,
            verified_size: false,
        },
    );
}

/// This app's version: what an update must be strictly newer than.
pub const CURRENT: &str = update::CURRENT;

#[derive(Clone, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading(f64),
    /// A download kept from before is being verified again.
    Verifying,
    Ready,
    Installing,
}

#[derive(Debug, Default)]
pub(super) struct Updates {
    phase: Phase,
    /// The verified download waiting to be installed.
    staged: Option<Staged>,
    /// The release being downloaded.
    offer: Option<Offer>,
    /// The person asked for this check (its answer is shown, never quiet).
    asked: bool,
    started: Option<Instant>,
    last_check: f64,
    message: String,
    error: bool,
    /// The running check or download began while an update was waiting: if it
    /// finds nothing newer, or fails, that one is offered again.
    resume: bool,
    /// The person declined Windows' prompt for the staged version: quitting
    /// no longer installs it, Restart still does.
    declined: bool,
    /// `%LOCALAPPDATA%\Heffy` (the updates folder is inside).
    local: PathBuf,
    /// When the running stage started (Unix seconds) and which version it is for.
    result_started: f64,
    result_version: String,
    /// How many attempts the running stage has made (the brain reports each
    /// one; the controller's own failures count after them).
    result_attempts: usize,
    /// The answer is “there is a release, but not for this copy”: the one
    /// action is the releases page, never Check again.
    release_only: bool,
    /// The newer version a check found and this copy does not download
    /// (empty when none): the panel, Settings and the tray light up for it.
    available: String,
    /// The waiter's last refusal, shown in the UI until dismissed.
    refusal: Option<crate::preflight::Code>,
    /// The last update result read back from `update-result.json`.
    last: Option<retry::UpdateRecord>,
    /// A Repair installation is checking the kept download again: a pass
    /// installs it, a failure cleans it and checks for the update again.
    repairing: bool,
}

impl Controller {
    /// At launch: when the last check was, and a download kept from before,
    /// which is offered only after the brain verifies it again.
    pub(super) fn updates_start(&mut self) {
        self.upd.local = self.ports.local_dir.clone();
        self.upd.started = Some(Instant::now());
        self.upd.result_attempts = 0;
        self.upd.release_only = false;
        self.upd.available.clear();
        self.upd.last = None;
        self.upd.repairing = false;
        if self.ports.updates.elevated() {
            log("update: Heffy runs as administrator; updates are off");
            return;
        }
        // Read only after the elevation guard: an elevated copy touches
        // nothing in the local folder, not even the last result file.
        self.upd.last = retry::read_update_result(&self.upd.local);
        let Ok(Some(f)) = Folder::open(&self.upd.local, false) else {
            return;
        };
        self.upd.last_check = update::read_last_check(&f);
        // The waiter's refusal (a downgrade, or a declined UAC prompt) is
        // read once and shown in the app UI with its sentence and action.
        if let Some(code) = update::read_refusal(&f) {
            log(&format!("update: the last update was refused: {}", code.name()));
            self.upd.refusal = Some(code);
            f.remove(update::REFUSAL_FILE);
        }
        if !self.ports.updates.can_install() {
            return;
        }
        match update::kept_version(&f) {
            Some(v) if update::is_newer(&v, CURRENT) => {
                log(&format!("update: checking the downloaded Heffy {v} again"));
                self.upd.phase = Phase::Verifying;
                self.upd.result_started = now_unix();
                self.upd.result_version = v.clone();
                self.ports.updates.send(UpdateReq::Verify {
                    current: CURRENT.into(),
                    local: self.upd.local.clone(),
                });
            }
            // Installed already, or nothing usable: the folder is emptied.
            _ => f.clean(&[]),
        }
    }

    /// Tests: the last check was at `t` (unix seconds).
    #[cfg(test)]
    pub fn set_last_update_check_for_test(&mut self, t: f64) {
        self.upd.last_check = t;
    }

    /// Tests: Heffy started this long ago.
    #[cfg(test)]
    pub fn updates_started_ago(&mut self, d: std::time::Duration) {
        self.upd.started = Instant::now().checked_sub(d);
    }

    /// Each pass: the automatic check, once a day, when it is on.
    pub(super) fn updates_tick(&mut self) {
        let waited = self
            .upd
            .started
            .is_some_and(|t| t.elapsed() >= update::FIRST_CHECK_AFTER);
        if waited
            && matches!(self.upd.phase, Phase::Idle | Phase::Ready)
            && self.ports.updates.can_install()
            && !self.ports.updates.elevated()
            && self.settings.onboarded
            && update::due(self.settings.update_auto, self.upd.last_check, now_unix())
        {
            log("update: the daily check");
            self.check_updates(false);
        }
    }

    fn check_updates(&mut self, asked: bool) {
        if self.ports.updates.elevated() {
            self.upd.message = update::ADMIN.into();
            self.upd.error = false;
            return;
        }
        // While an update waits the check still runs: a person who put off
        // 0.3.0 must be able to get the 0.3.1 that fixes something.
        match self.upd.phase {
            Phase::Idle | Phase::Ready => {}
            _ => return,
        }
        self.upd.resume = self.upd.phase == Phase::Ready && self.upd.staged.is_some();
        self.upd.asked = asked;
        self.upd.phase = Phase::Checking;
        self.upd.message.clear();
        self.upd.error = false;
        self.upd.release_only = false;
        self.upd.available.clear();
        self.upd.result_started = now_unix();
        self.upd.result_version.clear();
        self.upd.result_attempts = 0;
        // The time is kept before the answer, so a check that keeps failing
        // still asks GitHub only once a day.
        self.upd.last_check = now_unix();
        if self.ports.updates.can_install()
            && let Ok(Some(f)) = Folder::open(&self.upd.local, true)
        {
            update::write_last_check(&f, self.upd.last_check);
        }
        self.ports.updates.send(UpdateReq::Check {
            current: CURRENT.into(),
        });
    }

    pub(super) fn on_update(&mut self, m: UpdateMsg) {
        match m {
            UpdateMsg::Checked(o) if self.upd.phase == Phase::Checking => self.checked(o),
            UpdateMsg::Progress(p) => {
                if matches!(self.upd.phase, Phase::Downloading(_)) {
                    self.upd.phase = Phase::Downloading(p);
                }
            }
            UpdateMsg::Downloaded(o) if matches!(self.upd.phase, Phase::Downloading(_)) => self.downloaded(o),
            UpdateMsg::Verified(o) if self.upd.phase == Phase::Verifying => self.reverified(o),
            // One attempt of one stage ended: written with its real number,
            // the stage's start and the versions (recorded when it happened,
            // not once at the end).
            UpdateMsg::Attempted(stage, rec) => self.update_attempted(stage, rec),
            _ => {}
        }
    }

    /// Re-read the last result from disk after the controller wrote one.
    fn refresh_result(&mut self) {
        self.upd.last = retry::read_update_result(&self.upd.local);
    }

    /// One attempt of one stage ended: written with its real number, the
    /// stage's start and the target version (the worker knows the version
    /// only once the answer names it; the controller fills in what it knows).
    fn update_attempted(&mut self, stage: Stage, rec: retry::AttemptRecord) {
        self.upd.result_attempts = self.upd.result_attempts.max(rec.attempt);
        let mut rec = rec;
        if rec.version.is_empty() {
            rec.version = self.upd.result_version.clone();
        }
        let (local, started) = (self.upd.local.clone(), self.upd.result_started);
        record(&local, stage, started, &rec);
        self.refresh_result();
    }

    fn checked(&mut self, o: Outcome) {
        // What the person is back to if nothing newer turns up.
        let waiting = std::mem::take(&mut self.upd.resume);
        let back = if waiting { Phase::Ready } else { Phase::Idle };
        self.upd.phase = back.clone();
        // The brain's attempts of this stage were recorded as they happened
        // (UpdateMsg::Attempted); only the controller's own failures are
        // recorded here, as the next attempt.
        let after = self.upd.result_attempts;
        let started = self.upd.result_started;
        let local = self.upd.local.clone();
        match o {
            Outcome::Available(offer) => {
                log(&format!("update: Heffy {} is available", offer.version));
                if !self.ports.updates.can_install() {
                    self.upd.message = format!("Heffy {} is out. Get it from the releases page.", offer.version);
                    self.upd.release_only = true;
                    self.upd.available = offer.version.clone();
                    return;
                }
                if waiting
                    && self
                        .upd
                        .staged
                        .as_ref()
                        .is_some_and(|s| !update::is_newer(&offer.version, &s.version))
                {
                    log("update: nothing newer than the one waiting");
                    return;
                }
                if let Err(e) = Folder::open(&self.upd.local, true) {
                    record_failed(&local, Stage::Check, started, "", after, &e);
                    self.refresh_result();
                    return self.check_failed(e, back);
                }
                self.upd.resume = waiting;
                self.upd.phase = Phase::Downloading(0.0);
                self.upd.result_started = now_unix();
                self.upd.result_version = offer.version.clone();
                self.upd.result_attempts = 0;
                self.ports.updates.send(UpdateReq::Download {
                    current: CURRENT.into(),
                    local: self.upd.local.clone(),
                });
                self.upd.offer = Some(offer);
            }
            Outcome::UpToDate(m) => {
                log("update: nothing to install");
                self.upd.message = m;
            }
            // A release exists but not for this copy (or it cannot be
            // verified at all): the releases page is the one next action.
            Outcome::NoBuild(m) | Outcome::NoKey(m) => {
                log("update: nothing to install");
                self.upd.message = m;
                self.upd.release_only = true;
            }
            Outcome::Failed(m) => self.check_failed(m, back),
            Outcome::Downloaded(_) | Outcome::Verified(_) => {
                record_failed(&local, Stage::Check, started, "", after, update::UNREADABLE);
                self.refresh_result();
                self.check_failed(update::UNREADABLE.into(), back)
            }
        }
    }

    /// A check failed: said, and the update that was waiting still waits.
    fn check_failed(&mut self, why: String, back: Phase) {
        log("update: the check failed");
        self.upd.phase = back;
        self.upd.offer = None;
        self.upd.message = why;
        self.upd.error = true;
    }

    /// The file the brain names must be the one in our folder, with its
    /// signed manifest beside it.
    fn kept_here(&self, f: &Folder, offer: &Offer) -> bool {
        let expected = f.path().join(&offer.name);
        offer.path.as_deref().map(|p| p.to_string_lossy().to_lowercase())
            == Some(expected.to_string_lossy().to_lowercase())
            && f.exists(update::MANIFEST)
            && f.exists(update::SIGNATURE)
    }

    fn downloaded(&mut self, o: Outcome) {
        self.upd.phase = Phase::Idle;
        let waiting = std::mem::take(&mut self.upd.resume);
        let after = self.upd.result_attempts;
        let started = self.upd.result_started;
        let local = self.upd.local.clone();
        let target = self.upd.result_version.clone();
        let offer = match o {
            Outcome::Downloaded(offer) => offer,
            // The brain's attempts were recorded as they happened; only a
            // failure the controller hit itself or a worker failure before
            // any attempt ran (for example the folder could not be opened)
            // is recorded here.
            Outcome::Failed(m) => {
                if after == 0 {
                    record_failed(&local, Stage::Download, started, &target, 0, &m);
                    self.refresh_result();
                }
                return self.download_failed(m, waiting);
            }
            _ => {
                record_failed(&local, Stage::Download, started, &target, after, update::UNREADABLE);
                self.refresh_result();
                return self.download_failed(update::UNREADABLE.into(), waiting);
            }
        };
        let f = match Folder::open(&self.upd.local, false) {
            Ok(Some(f)) => f,
            Ok(None) => {
                record_failed(&local, Stage::Download, started, &target, after, update::UNREADABLE);
                self.refresh_result();
                return self.download_failed(update::UNREADABLE.into(), waiting);
            }
            Err(e) => {
                record_failed(&local, Stage::Download, started, &target, after, &e);
                self.refresh_result();
                return self.download_failed(e, waiting);
            }
        };
        // And the release the one this check offered.
        let same = self
            .upd
            .offer
            .as_ref()
            .is_some_and(|w| w.sha256 == offer.sha256 && w.size == offer.size && w.version == offer.version);
        if !same || !self.kept_here(&f, &offer) {
            record_failed(&local, Stage::Download, started, &target, after, update::UNREADABLE);
            self.refresh_result();
            f.clean(&[]);
            self.upd.staged = None;
            return self.update_failed(update::UNREADABLE.into());
        }
        let staged = Staged::of(&offer);
        f.clean(&staged.files());
        f.remove(update::DECLINED_FILE);
        log(&format!("update: Heffy {} is downloaded and verified", staged.version));
        self.upd.offer = None;
        self.upd.staged = Some(staged);
        self.upd.declined = false;
        self.upd.refusal = None;
        self.upd.phase = Phase::Ready;
        self.upd.message.clear();
        self.upd.error = false;
    }

    /// The kept download after a restart: offered only when the brain
    /// verified it again; anything else is removed without a word (the usual
    /// case is that it was installed). A Repair installation checks the kept
    /// download by the same rules: a pass installs it at once, a failure
    /// removes it and checks for the update again.
    fn reverified(&mut self, o: Outcome) {
        self.upd.phase = Phase::Idle;
        let repairing = std::mem::take(&mut self.upd.repairing);
        let after = self.upd.result_attempts;
        let started = self.upd.result_started;
        let target = self.upd.result_version.clone();
        let local = self.upd.local.clone();
        // A worker failure opening the folder or holding the files arrives
        // without an Attempted event: persist it as this stage's terminal
        // failure so Settings never keeps an older, unrelated result.
        if let Outcome::Failed(m) = &o
            && after == 0
        {
            record_failed(&local, Stage::Verify, started, &target, 0, m);
            self.refresh_result();
        }
        let Ok(Some(f)) = Folder::open(&self.upd.local, false) else {
            record_failed(
                &local,
                Stage::Verify,
                started,
                &target,
                after,
                "The updates folder is not available.",
            );
            self.refresh_result();
            if repairing {
                // Nothing is kept to repair with: check for the update again.
                self.upd.staged = None;
                self.upd.offer = None;
                return self.check_updates(true);
            }
            // The person sees why the waiting update was dropped.
            return self.update_failed("The updates folder is not available.".into());
        };
        if repairing {
            match o {
                Outcome::Verified(offer) if self.kept_here(&f, &offer) => {
                    let staged = Staged::of(&offer);
                    // A task may have started while the brain verified the
                    // kept installer: never close Heffy and start the
                    // installer during it. Keep the staged update, its
                    // declined marker and the failed result; let the task
                    // finish and the person press Repair again.
                    if self.busy() {
                        log("update: repair verified the update while a task runs; it waits for the task to end");
                        self.upd.staged = Some(staged);
                        self.upd.phase = Phase::Ready;
                        self.upd.message.clear();
                        self.upd.error = false;
                        self.notice(update::STOP_TASK_FIRST);
                        return;
                    }
                    // The same version preflight the waiter runs: the
                    // package's own ProductVersion must be the signed one.
                    if let Err(e) = update::retained_version_preflight(&self.upd.local, &staged) {
                        log(
                            "update: the kept installer failed its version check for repair; checking for the update again",
                        );
                        record_failed(&local, Stage::Install, now_unix(), &staged.version, after, &e);
                        self.refresh_result();
                        f.clean(&[]);
                        self.upd.staged = None;
                        self.upd.offer = None;
                        self.upd.phase = Phase::Idle;
                        return self.check_updates(true);
                    }
                    f.clean(&staged.files());
                    f.remove(update::DECLINED_FILE);
                    self.upd.declined = false;
                    self.upd.message.clear();
                    self.upd.error = false;
                    self.upd.refusal = None;
                    log(&format!(
                        "update: the kept Heffy {} passed its checks again; repairing the installation",
                        staged.version
                    ));
                    match self.ports.updates.launch(&self.upd.local, &staged, true) {
                        Ok(()) => {
                            self.upd.staged = Some(staged);
                            self.upd.phase = Phase::Installing;
                            log(&format!(
                                "update: installing Heffy {} to repair the installation and opening it again",
                                self.upd.staged.as_ref().map(|s| s.version.as_str()).unwrap_or("")
                            ));
                            self.shutdown();
                            self.quit = true;
                            self.effects.push(Effect::Quit);
                        }
                        Err(e) => {
                            // The retained package failed its launch-time
                            // integrity check (or the waiter could not be
                            // started): remove it and check fresh.
                            log(
                                "update: the installer could not be started for the repair; checking for the update again",
                            );
                            record_failed(&local, Stage::Install, now_unix(), &staged.version, 0, &e);
                            self.refresh_result();
                            self.upd.staged = None;
                            self.upd.offer = None;
                            self.upd.phase = Phase::Idle;
                            f.clean(&[]);
                            self.upd.message = e;
                            self.upd.error = true;
                            return self.check_updates(true);
                        }
                    }
                    return;
                }
                _ => {
                    log("update: the kept download did not pass its checks for repair; checking for the update again");
                    f.clean(&[]);
                    self.upd.staged = None;
                    self.upd.offer = None;
                    self.refresh_result();
                    return self.check_updates(true);
                }
            }
        }
        match o {
            Outcome::Verified(offer) if self.kept_here(&f, &offer) => {
                let staged = Staged::of(&offer);
                f.clean(&staged.files());
                log(&format!(
                    "update: Heffy {} is downloaded, verified again, and waits to be installed",
                    staged.version
                ));
                self.upd.declined = update::declined(&f, &staged.version);
                self.upd.staged = Some(staged);
                self.upd.phase = Phase::Ready;
                self.refresh_result();
            }
            // A kept download that fails its second check is said, not
            // dropped in silence: the panel shows the reason and the one
            // next action, and the folder is emptied.
            Outcome::Failed(m) => {
                log("update: the kept download did not verify again and was removed");
                f.clean(&[]);
                self.update_failed(m);
                self.refresh_result();
            }
            _ => {
                record_failed(&local, Stage::Verify, started, &target, after, update::UNREADABLE);
                log("update: the kept download did not verify again and was removed");
                f.clean(&[]);
                self.update_failed(update::UNREADABLE.into());
                self.refresh_result();
            }
        }
    }

    /// The download of a newer release failed. A waiting update may have
    /// been touched by it, so it is not trusted as it was: the brain checks
    /// it again, and it is offered again only if that passes.
    fn download_failed(&mut self, why: String, waiting: bool) {
        self.update_failed(why);
        if waiting && self.upd.staged.is_some() {
            log("update: the waiting update is checked again");
            // The fallback verification is its own stage with its own start,
            // version and attempt count, not the failed download's context.
            if let Some(s) = self.upd.staged.take() {
                self.upd.result_version = s.version;
            }
            self.upd.result_started = now_unix();
            self.upd.result_attempts = 0;
            self.upd.phase = Phase::Verifying;
            self.ports.updates.send(UpdateReq::Verify {
                current: CURRENT.into(),
                local: self.upd.local.clone(),
            });
        }
    }

    fn update_failed(&mut self, why: String) {
        log("update: the check or download failed");
        self.upd.phase = Phase::Idle;
        self.upd.offer = None;
        self.upd.message = why;
        self.upd.error = true;
    }

    pub(super) fn on_update_action(&mut self, a: UiAction) {
        match a {
            UiAction::CheckUpdates { injected: true } => {
                log("update: a check asked by a program, so nothing was checked");
            }
            UiAction::CheckUpdates { .. } if self.busy() => {
                log("update: a check asked during a task, so nothing was checked");
            }
            UiAction::CheckUpdates { .. } => self.check_updates(true),
            UiAction::RestartToUpdate { injected } => self.restart_to_update(injected),
            UiAction::RepairInstallation { injected: true } => {
                log("update: a repair asked by a program was ignored");
            }
            UiAction::RepairInstallation { .. } => self.repair_installation(),
            UiAction::DismissUpdateRefusal => {
                if self.upd.refusal.take().is_some() {
                    log("update: the refusal notice was dismissed");
                }
            }
            UiAction::UpdateNoticeShown => {
                // Seeing the notice decides nothing: automatic checks start
                // only when the person turns them on, on the notice or in
                // Settings (R1-7). Until then the setting stays unset.
            }
            UiAction::UpdateNotice { injected: true, .. } => {
                log("update: the notice was answered by a program, so nothing changed");
            }
            UiAction::UpdateNotice { .. } if self.busy() => {
                log("update: the notice was answered during a task, so nothing changed");
            }
            UiAction::UpdateNotice { keep, .. } => {
                let want = Some(keep);
                if self.settings.update_auto != want {
                    log(if keep {
                        "update: automatic updates kept on"
                    } else {
                        "update: automatic updates turned off"
                    });
                    self.settings.update_auto = want;
                    self.persist();
                }
            }
            _ => {}
        }
    }

    /// The notice goes to an installed copy that finished onboarding and has
    /// not decided yet, and never while it runs as administrator.
    fn update_notice_due(&self) -> bool {
        self.ports.updates.can_install()
            && !self.ports.updates.elevated()
            && self.settings.onboarded
            && self.settings.update_auto.is_none()
    }

    /// Repair installation: only after a failed last result. The kept
    /// download is verified again by the brain with the same signature,
    /// SHA-256 and size checks (no new download while it passes); a pass
    /// installs it, anything else is removed and the update is checked again.
    fn repair_installation(&mut self) {
        if !self.ports.updates.can_install() || self.ports.updates.elevated() {
            return;
        }
        if self.busy() {
            log("update: repair refused while a task runs");
            self.notice(update::STOP_TASK_FIRST);
            return;
        }
        if !matches!(self.upd.phase, Phase::Idle | Phase::Ready) {
            return;
        }
        if !self.upd.last.as_ref().is_some_and(|r| !r.effective().ok) {
            log("update: nothing failed, so there is nothing to repair");
            return;
        }
        let target = self
            .upd
            .last
            .as_ref()
            .map(|r| r.effective().to.clone())
            .unwrap_or_default();
        log("update: repairing the installation from the kept download");
        self.upd.repairing = true;
        self.upd.staged = None;
        self.upd.offer = None;
        self.upd.message.clear();
        self.upd.error = false;
        self.upd.release_only = false;
        self.upd.available.clear();
        self.upd.phase = Phase::Verifying;
        self.upd.result_started = now_unix();
        self.upd.result_version = target;
        self.upd.result_attempts = 0;
        self.ports.updates.send(UpdateReq::Verify {
            current: CURRENT.into(),
            local: self.upd.local.clone(),
        });
    }

    /// Restart: never while the agent acts. The waiter is started now (it
    /// checks the installer before anything runs), then Heffy quits.
    fn restart_to_update(&mut self, injected: bool) {
        if injected {
            log("update: a synthetic Restart was ignored");
            self.trace("restart_to_update:injected".into());
            return;
        }
        let Some(s) = self.upd.staged.clone().filter(|_| self.upd.phase == Phase::Ready) else {
            return;
        };
        if self.busy() {
            log("update: restart refused while a task runs");
            self.notice(update::STOP_TASK_FIRST);
            return;
        }
        // Asked for in person: a prompt declined earlier no longer holds it back.
        if let Ok(Some(f)) = Folder::open(&self.upd.local, false) {
            f.remove(update::DECLINED_FILE);
        }
        self.upd.declined = false;
        match self.ports.updates.launch(&self.upd.local, &s, true) {
            Ok(()) => {
                log(&format!("update: installing Heffy {} and opening it again", s.version));
                self.upd.phase = Phase::Installing;
                self.shutdown();
                self.quit = true;
                self.effects.push(Effect::Quit);
            }
            Err(e) => {
                log("update: the installer could not be started");
                record_failed(&self.upd.local, Stage::Install, now_unix(), &s.version, 0, &e);
                self.refresh_result();
                self.upd.staged = None;
                self.upd.phase = Phase::Idle;
                if let Ok(Some(f)) = Folder::open(&self.upd.local, false) {
                    f.clean(&[]);
                }
                self.upd.message = e;
                self.upd.error = true;
            }
        }
    }

    /// Quit with a downloaded update: it installs now (Windows asks first),
    /// unless the person said no to that prompt for this version before.
    pub(super) fn update_on_quit(&mut self) {
        if self.upd.phase != Phase::Ready || self.upd.declined {
            return;
        }
        let Some(s) = self.upd.staged.clone() else { return };
        match self.ports.updates.launch(&self.upd.local, &s, false) {
            Ok(()) => {
                log(&format!("update: installing Heffy {} after quitting", s.version));
                self.upd.phase = Phase::Installing;
            }
            Err(e) => {
                log("update: the installer could not be started at quit");
                record_failed(&self.upd.local, Stage::Install, now_unix(), &s.version, 0, &e);
                self.refresh_result();
                // The installer did not run, so nothing was installed: the
                // download stays in the folder, and the next start verifies
                // it again and offers it once more.
                self.upd.message = e;
                self.upd.error = true;
            }
        }
    }

    /// Quit without a real click: nothing is installed, and the person can
    /// still press Restart on the card later.
    pub(super) fn update_quit_ignored(&self) {
        if self.upd.phase == Phase::Ready {
            log("update: Quit without a real click does not install the update");
        }
    }

    pub(super) fn update_view(&self) -> UpdateView {
        let u = &self.upd;
        let (phase, progress) = match u.phase {
            Phase::Idle => ("idle", None),
            Phase::Checking => ("checking", None),
            Phase::Downloading(p) => ("downloading", Some(p)),
            Phase::Verifying => ("verifying", None),
            Phase::Ready => ("ready", None),
            Phase::Installing => ("installing", None),
        };
        let (version, size, notes) = match (&u.staged, &u.offer) {
            (Some(s), _) if matches!(u.phase, Phase::Ready | Phase::Installing) => {
                (s.version.clone(), s.size, s.notes_url.clone())
            }
            (_, Some(o)) => (o.version.clone(), o.size, o.notes_url.clone()),
            _ => (String::new(), 0, String::new()),
        };
        // A release this copy cannot take is answered by the releases page,
        // never by Check again; every failure gets the action its class asks
        // for.
        let action = if u.release_only {
            retry::Action::OpenReleases
        } else {
            let class: Option<ErrorClass> = if u.error {
                Some(retry::classify(&u.message))
            } else {
                None
            };
            retry::action_for(class, self.ports.updates.can_install(), &u.message)
        };
        let (refusal_code, refusal_sentence, refusal_action) = match u.refusal {
            Some(code) => {
                let (sentence, action) = crate::preflight::message(code);
                (code.name().to_string(), sentence.to_string(), action.to_string())
            }
            None => (String::new(), String::new(), String::new()),
        };
        let last = u.last.as_ref();
        let last_result = last.map(|r| r.sentence()).unwrap_or_default();
        let last_result_ok = last.is_none_or(|r| r.effective().ok);
        let repair = last.is_some_and(|r| !r.effective().ok)
            && self.ports.updates.can_install()
            && !self.ports.updates.elevated()
            && matches!(u.phase, Phase::Idle | Phase::Ready);
        UpdateView {
            phase: phase.into(),
            version,
            size,
            progress,
            message: u.message.clone(),
            error: u.error,
            last_check: u.last_check,
            notes_url: notes,
            releases_url: update::RELEASES_URL.into(),
            notice: self.update_notice_due(),
            can_install: self.ports.updates.can_install(),
            admin: self.ports.updates.elevated(),
            declined: u.declined && u.phase == Phase::Ready,
            action: action.as_str().into(),
            refusal_code,
            refusal_sentence,
            refusal_action,
            last_result,
            last_result_ok,
            repair,
            available: if self.ports.updates.elevated() {
                String::new()
            } else {
                u.available.clone()
            },
        }
    }
}
